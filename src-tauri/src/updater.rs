//! User-initiated updates only. Keep release selection and installation in
//! Rust. The webview never supplies a URL, a signature, or package bytes.
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use reqwest::{redirect::Policy, Client, ClientBuilder, StatusCode, Url};
use semver::Version;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tauri::{
    utils::{config::BundleType, platform::bundle_type},
    AppHandle, Emitter, Manager, State,
};
use tauri_plugin_updater::{Error as UpdateError, Update, UpdaterExt};
use tokio_util::sync::CancellationToken;

const RELEASES: &str = "https://github.com/jtw-code/docketed/releases";
const FEED: &str = "https://github.com/jtw-code/docketed/releases/latest/download/latest.json";
const MANUAL: &str = "Automatic updates are unavailable for this installation. Use the official installer or your package manager.";
const INVALID: &str =
    "The release or its signature could not be verified. No update was installed.";
const NETWORK: &str = "Could not retrieve the update. Check your network and try again.";
const CANCELLED: &str = "Update cancelled.";
const MAX_DOWNLOAD: usize = 256 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

struct Channel {
    target: &'static str,
    suffix: &'static str,
    key: PublicKey,
}

fn stable(version: &str) -> Result<Version> {
    let parsed = Version::parse(version).map_err(|_| INVALID)?;
    if !parsed.pre.is_empty() || !parsed.build.is_empty() || parsed.to_string() != version {
        return Err(INVALID);
    }
    Ok(parsed)
}

fn unpack(input: &str) -> Result<String> {
    if input.len() > 8192 {
        return Err(INVALID);
    }
    String::from_utf8(STANDARD.decode(input).map_err(|_| INVALID)?).map_err(|_| INVALID)
}

fn channel(app: &AppHandle) -> Result<Channel> {
    if cfg!(debug_assertions)
        || stable(env!("CARGO_PKG_VERSION")).is_err()
        || app.package_info().version.to_string() != env!("CARGO_PKG_VERSION")
    {
        return Err(MANUAL);
    }
    let (target, suffix) = match (std::env::consts::OS, std::env::consts::ARCH, bundle_type()) {
        ("macos", "aarch64", Some(BundleType::App)) => {
            // Tauri also reports App for an unbundled macOS executable.
            let path = tauri::utils::platform::current_exe().map_err(|_| MANUAL)?;
            if !path
                .parent()
                .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
                || !path
                    .ancestors()
                    .nth(3)
                    .is_some_and(|p| p.extension().is_some_and(|ext| ext == "app"))
                || path.starts_with("/Volumes")
                || path
                    .components()
                    .any(|c| c.as_os_str() == "AppTranslocation")
            {
                return Err(MANUAL);
            }
            ("darwin-aarch64", ".app.tar.gz")
        }
        ("windows", "x86_64", Some(BundleType::Nsis)) => ("windows-x86_64", "-setup.exe"),
        #[cfg(target_os = "linux")]
        ("linux", "x86_64", Some(BundleType::AppImage))
            if app
                .env()
                .appimage
                .is_some_and(|path| std::path::Path::new(&path).is_file()) =>
        {
            ("linux-x86_64", ".AppImage")
        }
        _ => return Err(MANUAL),
    };

    // Do not load the plugin for an unconfigured or manually repackaged build.
    // Pin to the same committed configuration validated by release assembly.
    let committed: Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).map_err(|_| MANUAL)?;
    let settings = app.config().plugins.0.get("updater").ok_or(MANUAL)?;
    if committed["bundle"]["createUpdaterArtifacts"] != true
        || settings != &committed["plugins"]["updater"]
        || settings["endpoints"] != json!([FEED])
        || settings
            .as_object()
            .ok_or(MANUAL)?
            .keys()
            .any(|k| !matches!(k.as_str(), "endpoints" | "pubkey"))
    {
        return Err(MANUAL);
    }
    let public = unpack(settings["pubkey"].as_str().ok_or(MANUAL)?).map_err(|_| MANUAL)?;
    let key = PublicKey::decode(&public).map_err(|_| MANUAL)?;
    app.plugin(tauri_plugin_updater::Builder::new().build())
        .map_err(|_| MANUAL)?;
    Ok(Channel {
        target,
        suffix,
        key,
    })
}

struct Offer {
    update: Update,
    checksum: [u8; 32],
}

#[derive(Default)]
struct Session {
    offer: Option<Offer>,
    task: Option<CancellationToken>,
    installing: bool,
}

pub struct Updates {
    channel: Result<Channel>,
    session: Arc<Mutex<Session>>,
}

pub fn setup(app: &AppHandle) {
    app.manage(Updates {
        channel: channel(app),
        session: Default::default(),
    });
}

// Hold the single job slot until a command finishes, including cancellation
// and errors. During install, ownership moves to the blocking installer task.
struct Job {
    session: Arc<Mutex<Session>>,
    cancel: CancellationToken,
}

fn lock(state: &Mutex<Session>) -> MutexGuard<'_, Session> {
    state.lock().unwrap_or_else(|error| error.into_inner())
}
impl Job {
    fn start(state: &Updates) -> Result<(Self, Option<Offer>)> {
        let mut session = lock(&state.session);
        if session.task.is_some() {
            return Err("An update operation is already running.");
        }
        let cancel = CancellationToken::new();
        session.task = Some(cancel.clone());
        Ok((
            Self {
                session: state.session.clone(),
                cancel,
            },
            session.offer.take(),
        ))
    }
    fn ready(&self) -> Result<MutexGuard<'_, Session>> {
        let session = lock(&self.session);
        if self.cancel.is_cancelled() {
            return Err(CANCELLED);
        }
        Ok(session)
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        let mut session = lock(&self.session);
        session.task = None;
        session.installing = false;
    }
}

#[tauri::command]
pub fn update_status(state: State<'_, Updates>) -> Value {
    match &state.channel {
        Ok(_) => json!({"enabled":true,"reason":""}),
        Err(reason) => json!({"enabled":false,"reason":reason}),
    }
}

#[tauri::command]
pub fn update_cancel(state: State<'_, Updates>) -> Result<()> {
    let mut session = lock(&state.session);
    if session.installing {
        return Err("Installation has already started.");
    }
    session.offer = None;
    if let Some(active) = &session.task {
        active.cancel();
    }
    Ok(())
}

// The stable feed first redirects to a tagged GitHub asset. Asset hosts may
// use temporary signed query strings. Never forward credentials or a referrer.
fn permitted(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && match url.host_str() {
            Some("github.com") => {
                url.path()
                    .starts_with("/jtw-code/docketed/releases/download/")
                    && url.query().is_none()
            }
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com") => true,
            _ => false,
        }
}

fn http(builder: ClientBuilder) -> ClientBuilder {
    builder
        .tls_backend_rustls()
        .no_proxy()
        .https_only(true)
        .referer(false)
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(Duration::from_secs(30))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() <= 4 && permitted(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("Unexpected release redirect")
            }
        }))
}

async fn get(
    url: &str,
    limit: usize,
    timeout: Duration,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>> {
    let client = http(Client::builder())
        .user_agent("docketed-updater")
        .timeout(timeout)
        .build()
        .map_err(|_| NETWORK)?;
    let mut response = client.get(url).send().await.map_err(|_| NETWORK)?;
    if response.status() != StatusCode::OK {
        return Err(NETWORK);
    }
    let total = response.content_length();
    if total.is_some_and(|n| n > limit as u64) {
        return Err(INVALID);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if chunk.len() > limit - bytes.len() {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    if bytes.is_empty() || total.is_some_and(|len| len != bytes.len() as u64) {
        return Err(INVALID);
    }
    Ok(bytes)
}

async fn check(app: &AppHandle, channel: &Channel) -> Result<Option<Offer>> {
    let updater = app
        .updater_builder()
        .target(channel.target)
        .endpoints(vec![FEED.parse().map_err(|_| MANUAL)?])
        .map_err(|_| MANUAL)?
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .configure_client(http)
        .build()
        .map_err(|_| MANUAL)?;
    let Some(update) = updater.check().await.map_err(|err| match err {
        UpdateError::TargetNotFound(_) | UpdateError::TargetsNotFound(_) => {
            "This release has no update package for this platform."
        }
        UpdateError::Serialization(_) | UpdateError::Semver(_) | UpdateError::UrlParse(_) => {
            INVALID
        }
        _ => NETWORK,
    })?
    else {
        return Ok(None);
    };
    let version = &update.version;
    let raw = &update.raw_json;
    let entry = &raw["platforms"][channel.target];
    let name = asset_name(channel, raw, env!("CARGO_PKG_VERSION"))?;
    let base = format!("{RELEASES}/download/v{version}");
    if raw["version"].as_str() != Some(version)
        || entry["url"].as_str() != Some(update.download_url.as_str())
        || entry["signature"].as_str() != Some(&update.signature)
        || raw["notes"].as_str() != update.body.as_deref()
    {
        return Err(INVALID);
    }

    // Older Tauri signatures cover the file but can omit its version. The
    // signed assembly report binds version, platform, notes and exact bytes.
    let report = get(
        &format!("{base}/release.json"),
        65536,
        Duration::from_secs(15),
        |_, _| {},
    )
    .await?;
    let sig = get(
        &format!("{base}/release.json.sig"),
        8192,
        Duration::from_secs(15),
        |_, _| {},
    )
    .await?;
    let checksum = verify_report(channel, raw, &name, &report, &sig)?;
    Ok(Some(Offer { update, checksum }))
}

fn asset_name(channel: &Channel, raw: &Value, installed: &str) -> Result<String> {
    let version = raw["version"].as_str().ok_or(INVALID)?;
    if stable(version)? <= stable(installed)? {
        return Err(INVALID);
    }
    let name = format!("docketed-{version}-{}{}", channel.target, channel.suffix);
    let entry = &raw["platforms"][channel.target];
    if entry["url"] != format!("{RELEASES}/download/v{version}/{name}") {
        return Err(INVALID);
    }
    Signature::decode(&unpack(entry["signature"].as_str().ok_or(INVALID)?)?)
        .map_err(|_| INVALID)?;
    Ok(name)
}

fn verify_report(
    channel: &Channel,
    raw: &Value,
    name: &str,
    report: &[u8],
    sig: &[u8],
) -> Result<[u8; 32]> {
    let version = raw["version"].as_str().ok_or(INVALID)?;
    let sig = Signature::decode(&unpack(
        std::str::from_utf8(sig).map_err(|_| INVALID)?.trim(),
    )?)
    .map_err(|_| INVALID)?;
    channel
        .key
        .verify(report, &sig, true)
        .map_err(|_| INVALID)?;
    let report: Value = serde_json::from_slice(report).map_err(|_| INVALID)?;
    let hex = report["sha256"][name].as_str().ok_or(INVALID)?;
    let notes = report["notes"].as_str().ok_or(INVALID)?;
    let mut platforms = report["platforms"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter(|platform| platform["target"] == channel.target);
    let platform = platforms.next().ok_or(INVALID)?;
    if report["tag"] != format!("v{version}")
        || platforms.next().is_some()
        || platform["version"] != version
        || platform["verified"] != true
        || platform["server_version"] != format!("docketed-server {version}")
        || !report["commit"].is_string()
        || platform["commit"] != report["commit"]
        || !raw["pub_date"].is_string()
        || report["pub_date"] != raw["pub_date"]
        || notes.is_empty()
        || raw["notes"].as_str() != Some(notes)
        || hex.len() != 64
        || !hex
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return Err(INVALID);
    }
    let mut checksum = [0; 32];
    for (i, byte) in checksum.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| INVALID)?;
    }
    Ok(checksum)
}

#[tauri::command]
pub async fn update_check(app: AppHandle, state: State<'_, Updates>) -> Result<Option<Value>> {
    let channel = state.channel.as_ref().map_err(|reason| *reason)?;
    let (job, _) = Job::start(&state)?;
    let offer = tokio::select! {
        biased;
        _ = job.cancel.cancelled() => return Err(CANCELLED),
        result = tokio::time::timeout(Duration::from_secs(40), check(&app, channel)) =>
            result.map_err(|_| NETWORK)??,
    };
    let info = offer
        .as_ref()
        .map(|o| json!({"version":o.update.version,"notes":o.update.body}));
    job.ready()?.offer = offer;
    Ok(info)
}

#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    state: State<'_, Updates>,
    version: String,
) -> Result<()> {
    state.channel.as_ref().map_err(|reason| *reason)?;
    let (job, offer) = Job::start(&state)?;
    let offer = offer
        .filter(|o| o.update.version == version)
        .ok_or("Check for updates again before installing.")?;
    let mut last = None;
    let progress = |received, total: Option<u64>| {
        if last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(100))
            || total == Some(received)
        {
            last = Some(Instant::now());
            let mut event = json!({"received":received,"installing":false});
            if let Some(size) = total {
                event["total"] = size.into();
            }
            let _ = app.emit("update-progress", event);
        }
    };
    let bytes = tokio::select! {
        biased;
        _ = job.cancel.cancelled() => return Err(CANCELLED),
        result = get(
            offer.update.download_url.as_str(),
            MAX_DOWNLOAD,
            Duration::from_secs(300),
            progress,
        ) => result?,
    };
    // The same owned byte buffer is hashed, verified by the plugin, then
    // passed directly to install(), which verifies its signature again.
    tokio::task::spawn_blocking(move || {
        if job.cancel.is_cancelled() {
            return Err(CANCELLED);
        }
        if Sha256::digest(&bytes).as_slice() != offer.checksum {
            return Err(INVALID);
        }
        offer.update.verify(&bytes).map_err(|_| INVALID)?;
        // Serialize this transition with update_cancel. No fallthrough from
        // a cancelled download may start an installer.
        job.ready()?.installing = true;
        app.emit(
            "update-progress",
            json!({"received":bytes.len(),"total":bytes.len(),"installing":true}),
        )
        .map_err(|_| "Could not notify the update window. Check for updates again.")?;
        offer
            .update
            .install(bytes)
            .map_err(|_| "Installation failed. Use the official installer to try again.")?;
        // On Windows the plugin exits after successfully launching NSIS.
        #[cfg(not(target_os = "windows"))]
        app.request_restart();
        Ok(())
    })
    .await
    .map_err(|_| "The update worker stopped unexpectedly.")?
}

#[cfg(test)]
mod tests {
    use super::*;

    // Public output of tests/release/check.py's synthetic Release. The
    // throwaway signing keys were destroyed with the offline container.
    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/release/public-fixture.json")).unwrap()
    }

    fn linux(f: &Value, key: &str) -> Channel {
        Channel {
            target: "linux-x86_64",
            suffix: ".AppImage",
            key: PublicKey::decode(&unpack(f[key].as_str().unwrap()).unwrap()).unwrap(),
        }
    }

    #[test]
    fn signed_report_binds_feed_to_the_verified_package() {
        let f = fixture();
        let raw = &f["feed"];
        let channel = linux(&f, "key");
        let name = asset_name(&channel, raw, "1.2.2").unwrap();
        let report = f["report"].as_str().unwrap().as_bytes();
        let sig = f["signature"].as_str().unwrap().as_bytes();
        let expected = verify_report(&channel, raw, &name, report, sig).unwrap();
        let payload = b"synthetic updater linux-x86_64";
        assert_eq!(expected.as_slice(), Sha256::digest(payload).as_slice());
        let signature = Signature::decode(
            &unpack(
                raw["platforms"][channel.target]["signature"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        channel.key.verify(payload, &signature, true).unwrap();
        assert!(channel.key.verify(b"altered", &signature, true).is_err());
        let mut changed = report.to_vec();
        changed.push(b' ');
        assert!(verify_report(&channel, raw, &name, &changed, sig).is_err());
        assert!(verify_report(&linux(&f, "wrong"), raw, &name, report, sig).is_err());
        assert!(verify_report(&channel, raw, &name, report, b"bad").is_err());
        for field in ["version", "notes", "pub_date"] {
            let mut edit = raw.clone();
            edit[field] = json!("2.0.0");
            assert!(verify_report(&channel, &edit, &name, report, sig).is_err());
        }
    }

    #[test]
    fn only_new_stable_releases_and_exact_platform_urls() {
        let f = fixture();
        let channel = linux(&f, "key");
        let raw = &f["feed"];
        for version in ["1.2.3", "2.0.0"] {
            assert!(asset_name(&channel, raw, version).is_err());
        }
        for version in ["v1.2.3", "1.2.4-rc.1", "1.2.4+abc", "malformed"] {
            assert!(stable(version).is_err());
        }
        for field in ["url", "signature"] {
            let mut edit = raw.clone();
            edit["platforms"][channel.target][field] = json!("https://example.invalid");
            assert!(asset_name(&channel, &edit, "1.0.0").is_err());
        }
        let mut edit = raw.clone();
        edit["platforms"][channel.target] = Value::Null;
        assert!(asset_name(&channel, &edit, "1.0.0").is_err());
        for path in [
            "http://github.com/jtw-code/docketed/releases/download/v1.2.3/x",
            "https://github.com/other/docketed/releases/download/v1.2.3/x",
            "https://github.com/jtw-code/other/releases/download/v1.2.3/x",
            "https://github.com:8443/jtw-code/docketed/releases/download/v1.2.3/x",
            "https://release-assets.githubusercontent.com.example.org/x",
            "https://user@objects.githubusercontent.com/x",
        ] {
            assert!(!permitted(&Url::parse(path).unwrap()));
        }
        assert!(permitted(
            &Url::parse(raw["platforms"][channel.target]["url"].as_str().unwrap()).unwrap()
        ));
    }

    #[test]
    fn cancellation_prevents_install_until_the_job_has_exited() {
        let state = Updates {
            channel: Err(MANUAL),
            session: Default::default(),
        };
        let (job, _) = Job::start(&state).unwrap();
        assert!(Job::start(&state).is_err());
        lock(&state.session).task.as_ref().unwrap().cancel();
        assert!(job.ready().is_err());
        assert!(Job::start(&state).is_err());
        drop(job);
        assert!(Job::start(&state).is_ok());
    }
}
