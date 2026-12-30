//! Desktop-only routing. A local credential is bound to one workspace and
//! agent. The client never chooses an origin or sends an upstream secret here.
use anyhow::{ensure, Result};
use axum::{
    extract::{Path, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use docketed_client::Client;
use docketed_storage::Service;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, RwLock},
};
use tokio::sync::OnceCell;

type Load = dyn Fn() -> Pin<Box<dyn Future<Output = Result<Client>> + Send>> + Send + Sync;
struct Pair {
    load: Box<Load>,
    client: OnceCell<Client>,
}

#[derive(Clone)]
pub(super) struct Upstream {
    pub workspace: String,
    pub client: Client,
}

#[derive(Default)]
pub struct Bridge {
    pairs: RwLock<HashMap<(String, String), Arc<Pair>>>,
}

pub fn local_digest(secret: &str) -> Result<String> {
    ensure!(
        secret.len() == 64 && secret.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid local credential"
    );
    use std::fmt::Write;
    let mut output = String::with_capacity(64);
    for b in Sha256::digest(secret.as_bytes()) {
        write!(output, "{b:02x}")?;
    }
    Ok(output)
}

async fn verify(client: &Client) -> Result<()> {
    let who = client.whoami().await?;
    ensure!(
        who["actor"]["origin"] == "agent" && who["credential_id"].is_string(),
        "Only a registered remote agent can use this connection"
    );
    Ok(())
}

impl Bridge {
    pub async fn register(
        &self,
        workspace: &str,
        local_secret: &str,
        client: Client,
    ) -> Result<()> {
        verify(&client).await?;
        self.register_lazy(workspace, &local_digest(local_secret)?, move || {
            let c = client.clone();
            async move { Ok(c) }
        })
    }
    pub fn register_lazy<F, Fut>(&self, workspace: &str, digest: &str, load: F) -> Result<()>
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Client>> + Send + 'static,
    {
        ensure!(
            workspace != "local"
                && !workspace.is_empty()
                && workspace.len() <= 80
                && workspace
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "Invalid workspace"
        );
        ensure!(
            digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid pairing"
        );
        let mut entries = self.pairs.write().unwrap_or_else(|e| e.into_inner());
        let key = (workspace.to_owned(), digest.to_owned());
        ensure!(
            !entries.keys().any(|(_, existing)| existing == digest),
            "Pairing already registered"
        );
        entries.insert(
            key,
            Arc::new(Pair {
                client: OnceCell::new(),
                load: Box::new(move || Box::pin(load())),
            }),
        );
        Ok(())
    }
    pub fn revoke(&self, workspace: &str, local_secret: &str) {
        if let Ok(key) = local_digest(local_secret) {
            self.revoke_digest(workspace, &key);
        }
    }
    pub fn revoke_digest(&self, workspace: &str, digest: &str) {
        self.pairs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(workspace.to_string(), digest.to_string()));
    }
    async fn resolve(&self, workspace: &str, secret: &str) -> Option<Client> {
        let key = (workspace.to_owned(), local_digest(secret).ok()?);
        let lookup = || {
            self.pairs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
                .cloned()
        };
        let pair = lookup()?;
        let client = pair.client.get_or_try_init(|| (pair.load)()).await.ok()?;
        verify(client).await.ok()?;
        // A revocation during an OS prompt or remote check wins.
        Arc::ptr_eq(&pair, &lookup()?).then(|| client.clone())
    }
}

async fn remote(
    State(bridge): State<Arc<Bridge>>,
    Path(workspace): Path<String>,
    mut request: Request,
    next: Next,
) -> Response {
    let auth = request.headers().get_all(header::AUTHORIZATION);
    let bearer = auth
        .iter()
        .next()
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split_once(' '));
    let Some((scheme, secret)) = bearer else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !scheme.eq_ignore_ascii_case("Bearer")
        || auth.iter().count() != 1
        || request.headers().keys().any(|name| {
            let name = name.as_str();
            name.starts_with("x-forwarded-")
                || matches!(
                    name,
                    "forwarded"
                        | "x-user-id"
                        | "x-actor-id"
                        | "x-agent-id"
                        | "x-owner-id"
                        | "x-remote-user"
                        | "x-auth-request-user"
                        | "x-authenticated-user"
                )
        })
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(client) = bridge.resolve(&workspace, secret).await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    request.headers_mut().remove(header::AUTHORIZATION);
    request
        .extensions_mut()
        .insert(Upstream { workspace, client });
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

pub fn desktop_router(store: Arc<Service>, port: u16, bridge: Arc<Bridge>) -> Router {
    let anonymous = super::router(store.clone(), port, vec![]).layer(middleware::from_fn(
        |request: Request, next: Next| async move {
            if request.headers().contains_key(header::AUTHORIZATION) {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            next.run(request).await
        },
    ));
    let agents = super::transport(
        store,
        port,
        vec![],
        Default::default(),
        true,
        "/mcp/{workspace}",
    )
    .layer(middleware::from_fn_with_state(bridge, remote));
    anonymous.merge(agents)
}
