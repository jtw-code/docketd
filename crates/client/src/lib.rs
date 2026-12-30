//! A client is bound to exactly one embedded service or verified HTTP server.
//! Workspace IDs are local routing keys. They never enter operation payloads.
mod events;
pub mod profiles;
mod reconnect;
mod remote;
mod workspaces;

use docketed_core::{model::Operation, Caller};
use docketed_storage::{auth::Access, Service};
use serde_json::{json, Value};
use std::{fmt, sync::Arc};

pub use events::Events;
pub use remote::{oidc::BrowserSignIn, validate_endpoint};
pub use workspaces::{ProjectRef, TicketRef, Workspaces};

pub type Result<T> = std::result::Result<T, Error>;

/// HTTP errors never retain response bodies, request URLs or headers.
#[derive(Debug)]
pub enum Error {
    InvalidEndpoint,
    InvalidCredential,
    Incompatible,
    Unsupported(&'static str),
    Transport,
    Timeout,
    TooLarge,
    InvalidResponse,
    Disconnected,
    Http(u16),
    Conflict(i64),
    Local(String),
    InvalidWorkspace,
    DuplicateWorkspace,
    UnknownWorkspace,
    WorkspaceMismatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidEndpoint => "Use an HTTPS server origin without credentials, paths, query or fragment. HTTP requires a literal loopback address.",
            Self::InvalidCredential => "Expected a 64-character hexadecimal credential",
            Self::Incompatible => "Incompatible docketed server. API v1 with operations and whoami is required.",
            Self::Unsupported(feature) => return write!(f, "This workspace does not support {feature}"),
            Self::Transport => "Cannot reach the workspace. Check its address, network and TLS certificate.",
            Self::Timeout => "Workspace request timed out. Check the current state before retrying a change.",
            Self::TooLarge => "Workspace request or response exceeds the size limit",
            Self::InvalidResponse => "Unexpected response from the workspace server",
            Self::Disconnected => "Workspace event stream disconnected",
            Self::Http(400) => "The server rejected the operation. Check the supplied fields.",
            Self::Http(401) => "The workspace credential is missing, invalid or expired",
            Self::Http(503) => "Workspace or membership checks are temporarily unavailable. Retry when the server reconnects.",
            Self::Http(403) => "Access denied. Check workspace permissions and allowed hosts.",
            Self::Http(300..=399) => "Workspace redirects are disabled. Use the destination server origin.",
            Self::Http(status) => return write!(f,"Workspace request failed (HTTP {status})"),
            Self::Conflict(revision) => return docketed_core::Conflict(*revision).fmt(f),
            Self::Local(message) => message,
            Self::InvalidWorkspace => "Invalid workspace ID",
            Self::DuplicateWorkspace => "Workspace ID already registered",
            Self::UnknownWorkspace => "Unknown or disconnected workspace",
            Self::WorkspaceMismatch => "References must belong to the same workspace and project scope",
        };
        f.write_str(message)
    }
}
impl std::error::Error for Error {}

#[derive(Clone)]
pub struct Client(Arc<Backend>);

enum Backend {
    Local(Arc<Service>),
    Remote(remote::Remote),
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0.as_ref() {
            Backend::Local(_) => "Client(embedded)",
            Backend::Remote(_) => "Client(remote)",
        })
    }
}

impl Client {
    pub fn embedded(service: Arc<Service>) -> Self {
        Self(Arc::new(Backend::Local(service)))
    }

    /// Validate the v1 handshake and caller before accepting a workspace.
    pub async fn connect(base: &str, token: Option<&str>) -> Result<Self> {
        let remote = remote::Remote::connect(base, token).await?;
        Ok(Self(Arc::new(Backend::Remote(remote))))
    }

    pub async fn run(&self, operation: Operation) -> Result<Value> {
        match self.0.as_ref() {
            Backend::Local(service) => {
                let service = service.clone();
                tokio::task::spawn_blocking(move || service.run(operation, Caller::Human))
                    .await
                    .map_err(|_| Error::Local("Storage worker failed".into()))?
                    .map_err(|e| match e.downcast_ref::<docketed_core::Conflict>() {
                        Some(conflict) => Error::Conflict(conflict.0),
                        None => Error::Local(e.to_string()),
                    })
            }
            Backend::Remote(remote) => remote.run(operation).await,
        }
    }

    /// The capabilities negotiated at connection time.
    pub async fn capabilities(&self) -> Result<Value> {
        Ok(match self.0.as_ref() {
            Backend::Local(_) => json!({
                "api_version": 1,
                "version": env!("CARGO_PKG_VERSION"),
                "capabilities": ["operations", "whoami","dashboards","pull_requests"],
            }),
            Backend::Remote(remote) => json!(remote.capabilities),
        })
    }

    pub async fn whoami(&self) -> Result<Value> {
        match self.0.as_ref() {
            Backend::Local(_) => Ok(json!(Access::local(Caller::Human.into()))),
            Backend::Remote(remote) => remote.whoami().await,
        }
    }

    /// Issuance, rotation and session operations return a new secret exactly
    /// once. The caller must store it privately and avoid logging the payload.
    pub async fn manage(&self, operation: Value) -> Result<Value> {
        match self.0.as_ref() {
            Backend::Local(_) => Err(Error::Unsupported("credential management")),
            Backend::Remote(remote) => remote.manage(operation).await,
        }
    }

    /// Embedded services already notify the host through Service::new.
    pub async fn subscribe(&self) -> Result<Events> {
        match self.0.as_ref() {
            Backend::Local(_) => Err(Error::Unsupported("remote events")),
            Backend::Remote(remote) => remote.subscribe().await,
        }
    }
}
