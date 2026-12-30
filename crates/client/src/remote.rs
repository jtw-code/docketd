use crate::{Error, Events, Result};
use docketed_core::model::{Actor, Operation};
use docketed_storage::auth::Role;
use reqwest::{
    header::{HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE},
    redirect::Policy,
    Client, RequestBuilder, Response, StatusCode, Url,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{io::Write, net::IpAddr, time::Duration};

pub(crate) mod oidc;

const CONNECT: Duration = Duration::from_secs(5);
const REQUEST: Duration = Duration::from_secs(20);
const MAX_REQUEST: usize = 2 * 1024 * 1024;
const MAX_RESPONSE: usize = 8 * 1024 * 1024;

/// Accept origins only. Validate the literal host before URL normalization
/// so numeric aliases such as 2130706433 cannot opt into cleartext transport.
pub fn validate_endpoint(input: &str) -> Result<String> {
    let (_, authority) = input.split_once("://").ok_or(Error::InvalidEndpoint)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if input.chars().any(|c| c.is_whitespace() || c.is_control())
        || authority.is_empty()
        || authority.ends_with(':')
        || authority.contains(['/', '\\', '@', '%', '?', '#'])
    {
        return Err(Error::InvalidEndpoint);
    }
    let url = Url::parse(input).map_err(|_| Error::InvalidEndpoint)?;
    if url.host().is_none() || url.port() == Some(0) {
        return Err(Error::InvalidEndpoint);
    }
    match url.scheme() {
        "https" => {}
        "http" => {
            let host = if let Some(v6) = authority.strip_prefix('[') {
                v6.split(']').next()
            } else {
                authority.split(':').next()
            };
            if !host
                .and_then(|s| s.parse::<IpAddr>().ok())
                .is_some_and(|ip| ip.is_loopback())
            {
                return Err(Error::InvalidEndpoint);
            }
        }
        _ => return Err(Error::InvalidEndpoint),
    }
    Ok(url.origin().ascii_serialization())
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Capabilities {
    api_version: u64,
    version: String,
    capabilities: Vec<String>,
}

impl Capabilities {
    fn supports(&self, name: &str) -> bool {
        self.capabilities.iter().any(|s| s == name)
    }
}

// Deserialize a client-side projection. The trusted Access type intentionally
// cannot be constructed by deserializing arbitrary JSON.
#[derive(Deserialize, Serialize)]
struct Approval {
    id: String,
    expires_at: i64,
    renewable: bool,
}
#[derive(Deserialize, Serialize)]
struct CallerInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    approval: Option<Approval>,
    actor: Actor,
    role: Role,
    projects: Option<Vec<String>>,
    write: bool,
    create_projects: bool,
    credential_id: Option<String>,
    expires_at: Option<i64>,
}

pub(crate) struct Remote {
    transport: Transport,
    pub capabilities: Capabilities,
}

struct Transport {
    endpoint: String,
    http: Client,
    authorization: Option<HeaderValue>,
}

impl Transport {
    fn new(base: &str, token: Option<&str>) -> Result<Self> {
        let endpoint = validate_endpoint(base)?;
        let authorization = token
            .map(|secret| {
                if secret.len() != 64 || !secret.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::InvalidCredential);
                }
                let mut header = HeaderValue::from_str(&format!("Bearer {secret}"))
                    .map_err(|_| Error::InvalidCredential)?;
                header.set_sensitive(true);
                Ok(header)
            })
            .transpose()?;
        // reqwest's rustls-no-provider feature uses the process provider.
        // Leave a provider chosen by the embedding application in place.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            #[allow(
                deprecated,
                reason = "The workspace uses the same ring provider on both sides of the connection"
            )]
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let http = Client::builder()
            .tls_backend_rustls()
            .redirect(Policy::none())
            .no_proxy()
            .referer(false)
            .retry(reqwest::retry::never())
            .connect_timeout(CONNECT)
            .read_timeout(Duration::from_secs(45))
            .build()
            .map_err(transport_error)?;
        Ok(Self {
            endpoint,
            http,
            authorization,
        })
    }
}

impl Remote {
    pub async fn connect(base: &str, token: Option<&str>) -> Result<Self> {
        let transport = Transport::new(base, token)?;
        let response = transport
            .json("capabilities", None)
            .await
            .map_err(|e| match e {
                Error::Http(404 | 405) => Error::Incompatible,
                other => other,
            })?;
        let capabilities: Capabilities =
            serde_json::from_value(response).map_err(|_| Error::Incompatible)?;
        if capabilities.api_version != 1
            || capabilities.version.is_empty()
            || !capabilities.supports("operations")
            || !capabilities.supports("whoami")
        {
            return Err(Error::Incompatible);
        }
        let remote = Self {
            transport,
            capabilities,
        };
        remote.whoami().await?;
        Ok(remote)
    }

    pub async fn whoami(&self) -> Result<Value> {
        let value = self.transport.json("whoami", None).await?;
        let caller: CallerInfo =
            serde_json::from_value(value).map_err(|_| Error::InvalidResponse)?;
        if caller.actor.id.is_empty()
            || caller.actor.owner_id.is_empty()
            || caller.credential_id.is_some() != self.transport.authorization.is_some()
        {
            return Err(Error::InvalidResponse);
        }
        Ok(json!(caller))
    }

    pub async fn run(&self, operation: Operation) -> Result<Value> {
        use Operation::*;
        if matches!(
            &operation,
            ListDashboards | SaveDashboard(_) | DeleteDashboard(_)
        ) && !self.capabilities.supports("dashboards")
        {
            return Err(Error::Unsupported("dashboards"));
        }
        if matches!(&operation, SaveView(input) if input.shared_with.is_some())
            && !self.capabilities.supports("shared_views")
        {
            return Err(Error::Unsupported("shared views"));
        }
        let writes_pr = match &operation {
            CreateTicket(t) => t.pull_request_url.is_some() || t.target_branch.is_some(),
            UpdateTicket(t) => t.pull_request_url.is_some() || t.target_branch.is_some(),
            _ => false,
        };
        if writes_pr && !self.capabilities.supports("pull_requests") {
            return Err(Error::Unsupported("pull requests"));
        }
        let list = matches!(
            operation,
            ListProjects
                | ListUsers
                | ListSavedViews
                | ListDashboards
                | RunSavedView(_)
                | ListLabels
                | ListTargetVersions
                | SearchTickets(_)
                | AggregateTickets(_)
        );
        let mut response = self
            .transport
            .json("operations", Some(encode(&operation)?))
            .await?;
        if list {
            let items = response
                .get_mut("items")
                .filter(|v| v.is_array())
                .ok_or(Error::InvalidResponse)?;
            return Ok(items.take());
        }
        Ok(response)
    }

    pub async fn manage(&self, operation: Value) -> Result<Value> {
        if !self.capabilities.supports("auth") {
            return Err(Error::Unsupported("credential management"));
        }
        if operation["action"]
            .as_str()
            .is_some_and(|s| s.contains("audit"))
            && !self.capabilities.supports("audit")
        {
            return Err(Error::Unsupported("audit"));
        }
        self.transport.json("auth", Some(encode(&operation)?)).await
    }

    pub async fn subscribe(&self) -> Result<Events> {
        if !self.capabilities.supports("events") {
            return Err(Error::Unsupported("remote events"));
        }
        let request = self
            .transport
            .request("events", None)
            .header(ACCEPT, "text/event-stream");
        let response = tokio::time::timeout(REQUEST, request.send())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(transport_error)?;
        check_response(&response, "text/event-stream")?;
        Ok(Events::new(response, self.transport.authorization.clone()))
    }
}

impl Transport {
    fn request(&self, route: &str, body: Option<Vec<u8>>) -> RequestBuilder {
        let url = format!("{}/api/v1/{route}", self.endpoint);
        let request = match body {
            Some(bytes) => self
                .http
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(bytes),
            None => self.http.get(url),
        };
        if let Some(value) = &self.authorization {
            request.header(AUTHORIZATION, value.clone())
        } else {
            request
        }
    }

    async fn json(&self, route: &str, body: Option<Vec<u8>>) -> Result<Value> {
        self.send_json(self.request(route, body)).await
    }

    async fn send_json(&self, request: RequestBuilder) -> Result<Value> {
        let mut response = request
            .header(ACCEPT, "application/json")
            .timeout(REQUEST)
            .send()
            .await
            .map_err(transport_error)?;
        let conflict = response.status() == StatusCode::CONFLICT;
        if !conflict {
            check_response(&response, "application/json")?;
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(Error::TooLarge);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            if chunk.len() > MAX_RESPONSE - bytes.len() {
                return Err(Error::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)?;
        if conflict {
            return Err(value["current_revision"]
                .as_i64()
                .map(Error::Conflict)
                .unwrap_or(Error::Http(409)));
        }
        if !value.is_object() || echoes_credential(&value, self.authorization.as_ref()) {
            return Err(Error::InvalidResponse);
        }
        Ok(value)
    }
}

fn check_response(response: &Response, media_type: &str) -> Result<()> {
    if response.status() != StatusCode::OK {
        return Err(Error::Http(response.status().as_u16()));
    }
    let matches = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(media_type));
    if !matches {
        return Err(Error::InvalidResponse);
    }
    Ok(())
}

pub(crate) fn transport_error(error: reqwest::Error) -> Error {
    if error.is_timeout() {
        Error::Timeout
    } else {
        Error::Transport
    }
}

// A misconfigured proxy may echo request headers inside a JSON response.
// Check decoded values as well as keys, including escaped strings.
pub(crate) fn echoes_credential(value: &Value, header: Option<&HeaderValue>) -> bool {
    fn contains(value: &Value, secret: &str) -> bool {
        match value {
            Value::String(s) => s.contains(secret),
            Value::Object(map) => map
                .iter()
                .any(|(k, v)| k.contains(secret) || contains(v, secret)),
            Value::Array(items) => items.iter().any(|v| contains(v, secret)),
            _ => false,
        }
    }
    header
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|secret| contains(value, secret))
}

fn encode(data: &impl Serialize) -> Result<Vec<u8>> {
    struct Body(Vec<u8>);
    impl Write for Body {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > MAX_REQUEST - self.0.len() {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut body = Body(Vec::new());
    serde_json::to_writer(&mut body, data).map_err(|_| Error::TooLarge)?;
    Ok(body.0)
}
