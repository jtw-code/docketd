//! Single-origin MCP authorization with pinned public clients. Browser
//! confirmation is bound to a short-lived cookie. Only the authenticated
//! desktop can approve a request and grant projects to its own agent.
use crate::config::Settings;
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Form, Json, Router,
};
use docketed_storage::auth::{AuthStore, OAuth, Registration};
use openidconnect::{PkceCodeChallenge, PkceCodeVerifier};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    issuer: String,
    clients: Vec<Registration>,
}
struct Server {
    config: Config,
    auth: Arc<dyn AuthStore>,
}
type App = State<Arc<Server>>;

pub(crate) fn router(
    settings: &Settings,
    auth: Arc<dyn AuthStore>,
) -> Result<(Router, Option<String>)> {
    let Some(path) = &settings.oauth_config else {
        auth.oauth(OAuth::Configure {
            issuer: String::new(),
            clients: vec![],
        })?;
        return Ok((Router::new(), None));
    };
    let config: Config =
        toml::from_str(&fs::read_to_string(path).context("Read OAuth client configuration")?)
            .ok()
            .context("Invalid OAuth configuration")?;
    let issuer = config.issuer.clone();
    let url = Url::parse(&issuer)?;
    ensure!(
        url.scheme() == "https"
            && url.origin().ascii_serialization() == issuer
            && !config.clients.is_empty(),
        "Configure an HTTPS OAuth origin and at least one client"
    );
    for client in &config.clients {
        let uri = Url::parse(&client.redirect_uri)?;
        let local = matches!(uri.host_str(), Some("127.0.0.1" | "[::1]"))
            && uri.scheme() == "http"
            && uri.port().is_some();
        let managed =
            uri.scheme() == "https" && client.owner_id.is_some() && client.agent_id.is_some();
        ensure!(
            (local || managed)
                && uri.username().is_empty()
                && uri.password().is_none()
                && uri.query().is_none()
                && uri.fragment().is_none()
                && uri.as_str() == client.redirect_uri
                && !client.client_id.is_empty()
                && client.client_id.len() <= 100
                && client
                    .client_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)),
            "Use exact loopback redirects or bind an HTTPS redirect to its managed owner and agent"
        );
    }
    auth.oauth(OAuth::Configure {
        issuer: issuer.clone(),
        clients: config.clients.clone(),
    })?;
    let app = Arc::new(Server { config, auth });
    Ok((
        Router::new()
            .route("/.well-known/oauth-protected-resource/mcp", get(resource))
            .route("/.well-known/oauth-protected-resource", get(resource))
            .route("/.well-known/oauth-authorization-server", get(metadata))
            .route("/oauth/authorize", get(authorize))
            .route("/oauth/ready", get(ready))
            .route("/oauth/token", post(token))
            .route("/oauth/revoke", post(revoke))
            .layer(DefaultBodyLimit::max(8192))
            .with_state(app),
        Some(issuer),
    ))
}
async fn resource(State(s): App) -> Json<Value> {
    Json(
        json!({"resource":format!("{}/mcp",s.config.issuer),"authorization_servers":[s.config.issuer],"scopes_supported":["mcp"],"bearer_methods_supported":["header"]}),
    )
}
async fn metadata(State(s): App) -> Json<Value> {
    let origin = &s.config.issuer;
    Json(
        json!({"issuer":origin,"authorization_endpoint":format!("{origin}/oauth/authorize"),
    "token_endpoint":format!("{origin}/oauth/token"),"revocation_endpoint":format!("{origin}/oauth/revoke"),
    "authorization_response_iss_parameter_supported":true,
    "response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],
    "code_challenge_methods_supported":["S256"],"scopes_supported":["mcp"],"token_endpoint_auth_methods_supported":["none"]}),
    )
}
struct Error(&'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = if self.0 == "temporarily_unavailable" {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, Json(json!({"error":self.0}))).into_response()
    }
}
const BAD: Error = Error("invalid_request");
const GRANT: Error = Error("invalid_grant");
async fn run(s: &Server, op: OAuth) -> Result<Value, Error> {
    let auth = s.auth.clone();
    tokio::task::spawn_blocking(move || auth.oauth(op))
        .await
        .map_err(|_| BAD)?
        .map_err(|e| {
            if e.is::<docketed_storage::auth::MembershipUnavailable>() {
                Error("temporarily_unavailable")
            } else {
                GRANT
            }
        })
}
#[derive(Deserialize)]
struct Start {
    client_id: String,
    redirect_uri: String,
    state: String,
    code_challenge: String,
    code_challenge_method: String,
    response_type: String,
    resource: String,
    scope: Option<String>,
}
fn valid_scope(scope: Option<&str>) -> bool {
    scope.is_none_or(|v| v == "mcp")
}
fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn page(request: &str, client: &str) -> Html<String> {
    Html(format!(
        r#"<!doctype html><html lang=en><meta charset=utf-8><title>Connect to docketed</title>
<meta http-equiv="refresh" content="3;url=/oauth/ready?request={request}">
<h1>Approve {client} in docketed</h1><p>Only continue if you started this connection yourself.</p>
<p>Open Settings → My agents → Connect. Select OAuth and enter this single-use request.</p><code>{request}</code>
<p>Keep this page open. It will return to your client after approval. This request expires in five minutes.</p></html>"#
    ))
}
async fn authorize(
    State(s): App,
    q: Result<Query<Start>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Error> {
    let Query(q) = q.map_err(|_| BAD)?;
    let c = s
        .config
        .clients
        .iter()
        .find(|c| c.client_id == q.client_id && c.redirect_uri == q.redirect_uri)
        .ok_or(BAD)?;
    if q.response_type != "code"
        || q.code_challenge_method != "S256"
        || q.state.is_empty()
        || q.state.len() > 1024
        || q.resource != format!("{}/mcp", s.config.issuer)
        || !valid_scope(q.scope.as_deref())
        || q.code_challenge.len() != 43
        || !q
            .code_challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err(BAD);
    }
    let result = run(
        &s,
        OAuth::Begin {
            client: c.clone(),
            state: q.state,
            challenge: q.code_challenge,
        },
    )
    .await?;
    let id = result["request"].as_str().ok_or(BAD)?;
    let cookie = format!(
        "__Host-docketd-agent-{id}={}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=300",
        result["cookie"].as_str().ok_or(BAD)?
    );
    Ok(([(header::SET_COOKIE, cookie)], page(id, &c.client_id)).into_response())
}
#[derive(Deserialize)]
struct Wait {
    request: String,
}
async fn ready(
    State(s): App,
    h: HeaderMap,
    Query(Wait { request }): Query<Wait>,
) -> Result<Response, Error> {
    if !valid_id(&request) {
        return Err(BAD);
    }
    let key = format!("__Host-docketd-agent-{request}=");
    let mut cookies = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|v| v.trim().strip_prefix(&key));
    let cookie = cookies.next().ok_or(BAD)?.to_string();
    if cookies.next().is_some() {
        return Err(BAD);
    }
    let result = run(
        &s,
        OAuth::Poll {
            request: request.clone(),
            cookie,
        },
    )
    .await?;
    if result.is_null() {
        return Ok(page(&request, "this connection").into_response());
    }
    let mut uri = Url::parse(result["redirect_uri"].as_str().ok_or(BAD)?).map_err(|_| BAD)?;
    uri.query_pairs_mut()
        .append_pair("code", result["code"].as_str().ok_or(BAD)?)
        .append_pair("state", result["state"].as_str().ok_or(BAD)?)
        .append_pair("iss", &s.config.issuer);
    Ok(Redirect::to(uri.as_str()).into_response())
}
#[derive(Deserialize)]
struct Exchange {
    grant_type: String,
    client_id: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    resource: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
}
async fn token(
    State(s): App,
    form: Result<Form<Exchange>, axum::extract::rejection::FormRejection>,
) -> Result<Json<Value>, Error> {
    let Form(q) = form.map_err(|_| BAD)?;
    let resource = format!("{}/mcp", s.config.issuer);
    if q.resource.as_ref().is_some_and(|r| r != &resource) || !valid_scope(q.scope.as_deref()) {
        return Err(BAD);
    }
    let client = q.client_id;
    let command = match q.grant_type.as_str() {
        "authorization_code" => {
            if q.resource.is_none() {
                return Err(BAD);
            }
            let v = q.code_verifier.ok_or(BAD)?;
            if !(43..=128).contains(&v.len())
                || !v
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            {
                return Err(BAD);
            }
            let challenge = PkceCodeChallenge::from_code_verifier_sha256(&PkceCodeVerifier::new(v))
                .as_str()
                .to_owned();
            OAuth::Exchange {
                client,
                challenge,
                code: q.code.ok_or(BAD)?,
                redirect: q.redirect_uri.ok_or(BAD)?,
            }
        }
        "refresh_token" => OAuth::Refresh {
            client,
            token: q.refresh_token.ok_or(BAD)?,
        },
        _ => return Err(Error("unsupported_grant_type")),
    };
    let result = run(&s, command).await?;
    if result.is_null() {
        return Err(GRANT);
    }
    Ok(Json(result))
}
#[derive(Deserialize)]
struct Revoke {
    client_id: String,
    token: String,
}
async fn revoke(
    State(s): App,
    form: Result<Form<Revoke>, axum::extract::rejection::FormRejection>,
) -> Result<StatusCode, Error> {
    let Form(q) = form.map_err(|_| BAD)?;
    run(
        &s,
        OAuth::Revoke {
            client: q.client_id,
            token: q.token,
        },
    )
    .await?;
    Ok(StatusCode::OK)
}
