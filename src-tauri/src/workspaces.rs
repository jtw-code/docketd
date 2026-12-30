//! Remote connections are private to the desktop. The anonymous local MCP
//! listener only receives the embedded service and cannot see this registry.
use docketed_client::{
    profiles::{Pairing, Profile, Profiles, Vault},
    BrowserSignIn, Client, Workspaces,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Emitter, State};

const VAULT_ERROR: &str = "Cannot access the OS credential store. Unlock it and retry.";
struct SystemVault;
impl SystemVault {
    fn entry(slot: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new("app.docketed.workspace", slot).map_err(|_| VAULT_ERROR.into())
    }
}
impl Vault for SystemVault {
    fn get(&self, slot: &str) -> Result<String, String> {
        Self::entry(slot)?
            .get_password()
            .map_err(|_| VAULT_ERROR.into())
    }
    fn put(&self, slot: &str, secret: &str) -> Result<(), String> {
        Self::entry(slot)?
            .set_password(secret)
            .map_err(|_| VAULT_ERROR.into())
    }
    fn remove(&self, slot: &str) -> Result<(), String> {
        match Self::entry(slot)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(VAULT_ERROR.into()),
        }
    }
}

#[derive(Default)]
struct Live {
    clients: Workspaces,
    streams: HashMap<String, tokio::task::JoinHandle<()>>,
}
impl Live {
    fn drop_connection(&mut self, id: &str) {
        if let Some(task) = self.streams.remove(id) {
            task.abort();
        }
        self.clients.remove(id);
    }
}
pub struct Registry {
    pub bridge: Arc<docketed_mcp::Bridge>,
    saved: Arc<Mutex<Profiles<SystemVault>>>,
    live: Mutex<Live>,
    // Never let a slow handshake reinsert a connection after removal.
    edit: tokio::sync::Mutex<()>,
    pending: Arc<tokio::sync::Mutex<Option<Attempt>>>,
}
impl Registry {
    pub fn new(path: PathBuf, local: Client) -> Self {
        let mut live = Live::default();
        live.clients
            .insert("local", local)
            .expect("reserved local workspace");
        let registry = Self {
            bridge: Arc::new(docketed_mcp::Bridge::default()),
            saved: Arc::new(Mutex::new(Profiles::new(path, SystemVault))),
            live: Mutex::new(live),
            edit: Default::default(),
            pending: Default::default(),
        };
        // This only reads public registration metadata. Resolve an agent
        // credential lazily on the first authenticated local call.
        let profiles = registry
            .saved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .list()
            .unwrap_or_default();
        for p in profiles {
            for pair in p.agents {
                let _ = registry.register(&p.id, pair);
            }
        }
        registry
    }
    fn register(&self, workspace: &str, pair: Pairing) -> Result<(), String> {
        let saved = self.saved.clone();
        let id = workspace.to_owned();
        let digest = pair.digest.clone();
        self.bridge
            .register_lazy(workspace, &digest, move || {
                let saved = saved.clone();
                let id = id.clone();
                let pair = pair.clone();
                async move {
                    let actor = pair.agent.clone();
                    let (p, token) = tokio::task::spawn_blocking(move || {
                        saved
                            .lock()
                            .map_err(|_| "Settings unavailable".to_string())?
                            .agent_token(&id, &pair)
                    })
                    .await?
                    .map_err(anyhow::Error::msg)?;
                    let client = Client::connect(&p.endpoint, Some(&token)).await?;
                    let who = client.whoami().await?;
                    anyhow::ensure!(
                        who["actor"]["id"] == actor
                            && who["actor"]["owner_id"] == p.actor_id
                            && who["actor"]["origin"] == "agent",
                        "Invalid pairing"
                    );
                    Ok(client)
                }
            })
            .map_err(|e| e.to_string())
    }
    pub fn client(&self, id: &str) -> Result<Client, String> {
        self.live
            .lock()
            .map_err(|_| "Workspace registry unavailable")?
            .clients
            .get(id)
            .map_err(|e| e.to_string())
    }
    async fn files<T: Send + 'static>(
        &self,
        task: impl FnOnce(&Profiles<SystemVault>) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let saved = self.saved.clone();
        tokio::task::spawn_blocking(move || {
            let saved = saved.lock().map_err(|_| "Workspace settings unavailable")?;
            task(&saved)
        })
        .await
        .map_err(|_| "Cannot access workspace settings")?
    }
    fn attach(&self, app: AppHandle, p: &Profile, client: Client) -> Result<(), String> {
        let mut live = self
            .live
            .lock()
            .map_err(|_| "Workspace registry unavailable")?;
        live.drop_connection(&p.id);
        live.clients
            .insert(&p.id, client.clone())
            .map_err(|e| e.to_string())?;
        live.streams
            .insert(p.id.clone(), tokio::spawn(watch(app, p.clone(), client)));
        Ok(())
    }
}

async fn watch(app: AppHandle, p: Profile, client: Client) {
    let emit = |event: Value| {
        let _ = app.emit(
            "workspace-event",
            json!({"workspace":p.id,"slot":p.slot,"event":event}),
        );
    };
    client.watch(&p.actor_id, emit).await;
}

#[tauri::command]
pub async fn workspace_list(state: State<'_, Registry>) -> Result<Vec<Value>, String> {
    state
        .files(|p| Ok(p.list()?.iter().map(public_profile).collect()))
        .await
}
fn public_profile(p: &Profile) -> Value {
    json!({"id":p.id,"name":p.name,"endpoint":p.endpoint,"actor_id":p.actor_id,"slot":p.slot,
        "browser":p.browser,"signed_out":p.signed_out,
        "agents":p.agents.iter().map(|a|&a.agent).collect::<Vec<_>>()})
}
#[tauri::command]
pub async fn workspace_pair(
    state: State<'_, Registry>,
    workspace: String,
    token: String,
) -> Result<Value, String> {
    let _edit = state.edit.lock().await;
    let id = workspace.clone();
    let profile = state.files(move |p| p.lookup(&id)).await?;
    let client = Client::connect(&profile.endpoint, Some(&token))
        .await
        .map_err(|e| e.to_string())?;
    let who = client.whoami().await.map_err(|e| e.to_string())?;
    if who["actor"]["origin"] != "agent" || who["actor"]["owner_id"] != profile.actor_id {
        return Err(
            "Use a dedicated agent token belonging to this workspace’s connected person.".into(),
        );
    }
    let agent = who["actor"]["id"]
        .as_str()
        .ok_or("Missing agent identity")?
        .to_string();
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot generate pairing credential")?;
    let secret = bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        use std::fmt::Write;
        write!(s, "{b:02x}").unwrap();
        s
    });
    let digest = docketed_mcp::local_digest(&secret).map_err(|e| e.to_string())?;
    let pair = Pairing {
        agent: agent.clone(),
        digest,
    };
    state.files(move |p| p.pair(&profile, pair, token)).await?;
    if let Err(e) = state.bridge.register(&workspace, &secret, client).await {
        let _ = state.files(move |p| p.unpair(&workspace, &agent)).await;
        return Err(e.to_string());
    }
    Ok(json!({"agent":agent,"secret":secret}))
}
#[tauri::command]
pub async fn workspace_unpair(
    state: State<'_, Registry>,
    workspace: String,
    agent: String,
) -> Result<(), String> {
    let _edit = state.edit.lock().await;
    let id = workspace.clone();
    let digest = state.files(move |p| p.unpair(&id, &agent)).await?;
    state.bridge.revoke_digest(&workspace, &digest);
    Ok(())
}

#[tauri::command]
pub async fn workspace_open(
    app: AppHandle,
    state: State<'_, Registry>,
    workspace: Option<String>,
    name: Option<String>,
    endpoint: Option<String>,
    token: Option<String>,
    mode: String,
) -> Result<Value, String> {
    let _edit = state.edit.lock().await;
    if !matches!(mode.as_str(), "test" | "save" | "connect") {
        return Err("Unknown connection action".into());
    }
    let (prior, endpoint, secret, browser) = state
        .files(move |profiles| {
            let prior = workspace
                .as_deref()
                .map(|id| profiles.lookup(id))
                .transpose()?;
            let endpoint = endpoint
                .or_else(|| prior.as_ref().map(|p| p.endpoint.clone()))
                .ok_or("Enter the server URL")?;
            let endpoint =
                docketed_client::validate_endpoint(&endpoint).map_err(|e| e.to_string())?;
            if prior.as_ref().is_some_and(|p| p.endpoint != endpoint) {
                return Err("Use a new workspace for a different server".into());
            }
            let browser = prior.as_ref().is_some_and(|p| p.browser && !p.signed_out);
            let secret = match token.filter(|v| !v.is_empty()) {
                Some(_) if browser => {
                    return Err(
                        "Sign out before replacing a browser session with a personal token".into(),
                    )
                }
                Some(value) => value,
                None => profiles.credential(prior.as_ref().ok_or("Enter your credential")?)?,
            };
            Ok((prior, endpoint, secret, browser))
        })
        .await?;
    let client = Client::connect(&endpoint, Some(&secret))
        .await
        .map_err(|e| e.to_string())?;
    let config = Connection {
        prior,
        endpoint,
        name,
        browser,
    };
    activate(app, &state, client, config, secret, &mode).await
}

struct Connection {
    prior: Option<Profile>,
    endpoint: String,
    name: Option<String>,
    browser: bool,
}

async fn activate(
    app: AppHandle,
    state: &Registry,
    client: Client,
    config: Connection,
    secret: String,
    mode: &str,
) -> Result<Value, String> {
    let Connection {
        prior,
        endpoint,
        name,
        browser,
    } = config;
    let access = client.whoami().await.map_err(|e| e.to_string())?;
    let actor = access["actor"]["id"]
        .as_str()
        .ok_or("Missing workspace identity")?
        .to_owned();
    if access["actor"]["origin"] != "human" || !access["credential_id"].is_string() {
        return Err("Use a personal credential for the desktop. Give agent credentials only to their own MCP clients.".into());
    }
    if prior.as_ref().is_some_and(|p| p.actor_id != actor) {
        return Err("Use a new workspace for a different identity".into());
    }
    let capabilities = client.capabilities().await.map_err(|e| e.to_string())?;
    if mode == "test" {
        return Ok(json!({"access":access,"capabilities":capabilities}));
    }
    let profile = if mode == "save" {
        let name = name.ok_or("Enter a workspace name")?;
        state
            .files(move |profiles| {
                if browser {
                    profiles.save_session(prior.as_ref(), &name, &endpoint, &actor, &secret)
                } else {
                    profiles.save(prior.as_ref(), &name, &endpoint, &actor, &secret)
                }
            })
            .await?
    } else {
        prior.ok_or("Missing workspace")?
    };
    state.attach(app, &profile, client)?;
    Ok(json!({"profile":public_profile(&profile),"access":access,"capabilities":capabilities}))
}

#[tauri::command]
pub async fn workspace_remove(state: State<'_, Registry>, workspace: String) -> Result<(), String> {
    let _edit = state.edit.lock().await;
    let id = workspace.clone();
    state.files(move |p| p.remove(&p.lookup(&id)?)).await?;
    state
        .live
        .lock()
        .map_err(|_| "Workspace registry unavailable")?
        .drop_connection(&workspace);
    Ok(())
}

#[tauri::command]
pub async fn workspace_manage(
    state: State<'_, Registry>,
    workspace: String,
    input: Value,
) -> Result<Value, String> {
    state
        .client(&workspace)?
        .manage(input)
        .await
        .map_err(|e| e.to_string())
}

// The webview receives only a local, single-use handle. A late cancel from
// a previous dialog cannot affect a new login. The endpoint and profile
// identity are captured at start, never accepted again at completion.
struct Attempt {
    handle: String,
    config: Connection,
    login: BrowserSignIn,
}

#[tauri::command]
pub async fn workspace_sign_in_start(
    app: AppHandle,
    state: State<'_, Registry>,
    workspace: Option<String>,
    name: String,
    endpoint: String,
) -> Result<String, String> {
    let _edit = state.edit.lock().await;
    let endpoint = docketed_client::validate_endpoint(&endpoint).map_err(|e| e.to_string())?;
    if !endpoint.starts_with("https://") {
        return Err("Browser sign-in requires an HTTPS workspace".into());
    }
    let name = name.trim().to_owned();
    let config = state
        .files(move |p| {
            let existing = workspace.as_deref().map(|id| p.lookup(id)).transpose()?;
            if existing.as_ref().is_some_and(|p| p.endpoint != endpoint) {
                return Err("Use a new workspace for a different server".into());
            }
            if name.is_empty()
                || name.len() > 80
                || name.chars().any(char::is_control)
                || name.eq_ignore_ascii_case("local")
                || p.list()?.iter().any(|p| {
                    Some(&p.id) != workspace.as_ref() && p.name.eq_ignore_ascii_case(&name)
                })
            {
                return Err("Choose a unique workspace name of up to 80 bytes".into());
            }
            Ok(Connection {
                prior: existing,
                endpoint,
                name: Some(name),
                browser: true,
            })
        })
        .await?;
    let old = state.pending.lock().await.take();
    if let Some(old) = old {
        let _ = old.login.cancel().await;
    }
    let handle = getrandom::u64()
        .map_err(|_| "Cannot create a sign-in handle")?
        .to_string();
    let mut login = BrowserSignIn::start(&config.endpoint).await.map_err(|_| {
        "Cannot start browser sign-in. Check the HTTPS server and its sign-in settings."
    })?;
    let target = handle.clone();
    let url = login
        .browser_url(move |code| {
            let _ = app.emit(
                "workspace-login-return",
                json!({"handle":target,"code":code}),
            );
        })
        .await;
    if !matches!(
        tokio::task::spawn_blocking(move || open::that_detached(url)).await,
        Ok(Ok(()))
    ) {
        let _ = login.cancel().await;
        return Err("Cannot open your default browser".into());
    }
    let deadline = login.deadline();
    let pending = state.pending.clone();
    *pending.lock().await = Some(Attempt {
        login,
        config,
        handle: handle.clone(),
    });
    let expiry = handle.clone();
    tokio::spawn(async move {
        tokio::time::sleep_until(deadline).await;
        let expired = pending.lock().await.take_if(|s| s.handle == expiry);
        if let Some(s) = expired {
            let _ = s.login.cancel().await;
        }
    });
    Ok(handle)
}

#[tauri::command]
pub async fn workspace_sign_in_cancel(
    state: State<'_, Registry>,
    handle: String,
) -> Result<(), String> {
    let attempt = state.pending.lock().await.take_if(|s| s.handle == handle);
    if let Some(s) = attempt {
        s.login
            .cancel()
            .await
            .map_err(|_| "Sign-in cancelled locally. The server will expire the code.")?;
    }
    Ok(())
}

#[tauri::command]
pub async fn workspace_sign_in_finish(
    app: AppHandle,
    state: State<'_, Registry>,
    handle: String,
    code: String,
) -> Result<Value, String> {
    let _edit = state.edit.lock().await;
    let Attempt { config, login, .. } = state
        .pending
        .lock()
        .await
        .take_if(|s| s.handle == handle)
        .ok_or("Sign-in expired. Start a new sign-in.")?;
    if let Some(previous) = config.prior.clone() {
        let same = state
            .files(move |p| Ok(p.lookup(&previous.id)? == previous))
            .await;
        if !matches!(same, Ok(true)) {
            let _ = login.cancel().await;
            return Err("Workspace changed. Start a new sign-in.".into());
        }
    }
    let secret = login
        .finish(&code)
        .await
        .map_err(|_| "Sign-in failed or expired. Start a new sign-in and use the latest code.")?;
    let client = Client::connect(&config.endpoint, Some(&secret))
        .await
        .map_err(|e| e.to_string())?;
    let previous = config
        .prior
        .as_ref()
        .filter(|p| p.browser && !p.signed_out)
        .and_then(|p| state.client(&p.id).ok());
    let result = activate(app, &state, client.clone(), config, secret, "save").await;
    // If the provider account changed or the vault could not be written,
    // revoke the unused new session. Otherwise retire any prior live session.
    if let Some(retire) = if result.is_ok() {
        previous
    } else {
        Some(client)
    } {
        tokio::spawn(async move {
            let _ = retire.manage(json!({"action":"sign_out"})).await;
        });
    }
    result
}

#[tauri::command]
pub async fn workspace_sign_out(
    state: State<'_, Registry>,
    workspace: String,
    slot: String,
    forget_only: bool,
) -> Result<Value, String> {
    let _edit = state.edit.lock().await;
    let id = workspace.clone();
    let prior = state.files(move |p| p.lookup(&id)).await?;
    if prior.slot != slot || !prior.browser || prior.signed_out {
        return Err("The browser session has changed. Reload the workspace settings.".into());
    }
    if !forget_only {
        let client = match state.client(&workspace) {
            Ok(c) => c,
            Err(_) => {
                let p = prior.clone();
                let secret = state.files(move |profiles| profiles.credential(&p)).await?;
                Client::connect(&prior.endpoint, Some(&secret))
                    .await
                    .map_err(|e| e.to_string())?
            }
        };
        client
            .manage(json!({"action":"sign_out"}))
            .await
            .map_err(|e| e.to_string())?;
    }
    let updated = state.files(move |p| p.forget_session(&prior)).await?;
    state
        .live
        .lock()
        .map_err(|_| "Workspace registry unavailable")?
        .drop_connection(&workspace);
    Ok(public_profile(&updated))
}
