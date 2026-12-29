//! Remote connections are private to the desktop. The anonymous local MCP
//! listener only receives the embedded service and cannot see this registry.
use docketd_client::{
    profiles::{Profile, Profiles, Vault},
    Client, Workspaces,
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
        keyring::Entry::new("app.docketd.workspace", slot).map_err(|_| VAULT_ERROR.into())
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
    saved: Arc<Mutex<Profiles<SystemVault>>>,
    live: Mutex<Live>,
    // Never let a slow handshake reinsert a connection after removal.
    edit: tokio::sync::Mutex<()>,
}
impl Registry {
    pub fn new(path: PathBuf, local: Client) -> Self {
        let mut live = Live::default();
        live.clients
            .insert("local", local)
            .expect("reserved local workspace");
        Self {
            saved: Arc::new(Mutex::new(Profiles::new(path, SystemVault))),
            live: Mutex::new(live),
            edit: Default::default(),
        }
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
pub async fn workspace_list(state: State<'_, Registry>) -> Result<Vec<Profile>, String> {
    state.files(|p| p.list()).await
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
    let (prior, endpoint, secret) = state
        .files(move |profiles| {
            let prior = workspace
                .as_deref()
                .map(|id| profiles.lookup(id))
                .transpose()?;
            let endpoint = endpoint
                .or_else(|| prior.as_ref().map(|p| p.endpoint.clone()))
                .ok_or("Enter the server URL")?;
            let endpoint =
                docketd_client::validate_endpoint(&endpoint).map_err(|e| e.to_string())?;
            if prior.as_ref().is_some_and(|p| p.endpoint != endpoint) {
                return Err("Use a new workspace for a different server".into());
            }
            let secret = match token.filter(|v| !v.is_empty()) {
                Some(value) => value,
                None => profiles.credential(prior.as_ref().ok_or("Enter your credential")?)?,
            };
            Ok((prior, endpoint, secret))
        })
        .await?;
    let client = Client::connect(&endpoint, Some(&secret))
        .await
        .map_err(|e| e.to_string())?;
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
            .files(move |profiles| profiles.save(prior.as_ref(), &name, &endpoint, &actor, &secret))
            .await?
    } else {
        prior.ok_or("Missing workspace")?
    };
    state.attach(app, &profile, client)?;
    Ok(json!({"profile":profile,"access":access,"capabilities":capabilities}))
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
