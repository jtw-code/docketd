// Personal Apple Silicon releases. gh owns authentication and talks only to github.com.
use anyhow::{ensure, Context, Result};
use semver::Version;
use serde::Deserialize;
use std::{fs, path::Path, process::Command};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    id: u64,
}
fn latest(releases: Vec<Release>) -> Option<(Version, Asset)> {
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix("mac-v")?).ok()?;
            if !version.pre.is_empty() || !version.build.is_empty() {
                return None;
            }
            let name = format!("docketd-{version}-arm64.dmg");
            let file = release.assets.into_iter().find(|a| a.name == name)?;
            Some((version, file))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
}

fn github(endpoint: &str) -> Result<Command> {
    let bin = Path::new("/opt/homebrew/bin/gh");
    ensure!(
        bin.is_file(),
        "Install GitHub CLI with brew install gh and run gh auth login."
    );
    let mut cmd = Command::new(bin);
    cmd.env("GH_PROMPT_DISABLED", "1")
        .args(["api", "--hostname", "github.com", endpoint]);
    Ok(cmd)
}

pub fn check(download: bool, cache: &Path) -> Result<String> {
    let response = github("repos/jtw-code/docketd/releases?per_page=100")?.output()?;
    ensure!(
        response.status.success(),
        "Could not read private releases. Check your connection and gh auth status."
    );
    let (version, asset) = latest(serde_json::from_slice(&response.stdout)?)
        .context("No personal Mac releases found.")?;
    if version <= Version::parse(env!("CARGO_PKG_VERSION"))? {
        return Ok("Current".into());
    }
    if !download {
        return Ok(version.to_string());
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context("Missing release checksum")?;
    let folder = cache.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&folder)?;
    let path = folder.join(&asset.name);
    let response = github(&format!(
        "repos/jtw-code/docketd/releases/assets/{}",
        asset.id
    ))?
    .args(["-H", "Accept: application/octet-stream"])
    .stdout(fs::File::create_new(&path)?)
    .stderr(std::process::Stdio::null())
    .status()?;
    let hash = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&path)
        .output()?;
    if !response.success()
        || !hash.status.success()
        || String::from_utf8_lossy(&hash.stdout)
            .split_whitespace()
            .next()
            != Some(digest)
    {
        let _ = fs::remove_file(path);
        anyhow::bail!("Download or checksum failed. Please retry.")
    }
    ensure!(
        Command::new("/usr/bin/open").arg(path).status()?.success(),
        "Could not open the verified disk image"
    );
    Ok(version.to_string())
}

#[test]
fn selects_highest_complete_stable_mac_release() {
    let releases=serde_json::from_value(serde_json::json!([
 {"tag_name":"mac-v0.9.0","draft":false,"prerelease":false,"assets":[{"name":"docketd-0.9.0-arm64.dmg","id":1}]},
 {"tag_name":"mac-v0.10.0","draft":false,"prerelease":false,"assets":[{"name":"docketd-0.10.0-arm64.dmg","id":2}]},
 {"tag_name":"mac-v1.0.0","draft":true,"prerelease":false,"assets":[{"name":"docketd-1.0.0-arm64.dmg","id":3}]},
 {"tag_name":"mac-v2.0.0","draft":false,"prerelease":false,"assets":[]}
 ])).unwrap();
    assert_eq!(latest(releases).unwrap().1.id, 2);
}
