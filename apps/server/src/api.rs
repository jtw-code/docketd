//! Transport authentication is per HTTP request, including MCP handshakes.
//! Never derive actors from request bodies or proxy-supplied user headers.
use crate::config::Settings;
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use docketed_core::{model::Operation, Caller, Conflict};
use docketed_storage::{
    auth::{Access, AuthStore, Forbidden, Manage},
    fault, Service,
};
use serde_json::{json, Value};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct Api {
    service: Arc<Service>,
    auth: Arc<dyn AuthStore>,
    required: bool,
    trusted_proxy: Option<IpAddr>,
    hosts: Vec<String>,
    port: u16,
    issuer: Option<String>,
}
fn error(code: StatusCode, message: &str) -> Response {
    (code, Json(json!({"error":message}))).into_response()
}
fn unauthorized() -> Response {
    let mut response = error(StatusCode::UNAUTHORIZED, "Invalid or missing credential");
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_static("Bearer realm=\"docketed\""),
    );
    response
}
fn bearer(headers: &HeaderMap) -> Option<&str> {
    if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
        return None;
    }
    let (kind, value) = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split_once(' ')?;
    (kind.eq_ignore_ascii_case("bearer") && value.len() == 64).then_some(value)
}
fn accepted(api: &Api, peer: SocketAddr, request: &Request) -> bool {
    let headers = request.headers();
    if api.trusted_proxy.is_some_and(|ip| ip != peer.ip()) {
        return false;
    }
    for header in headers.keys() {
        let name = header.as_str();
        if matches!(
            name,
            "x-forwarded-user"
                | "x-remote-user"
                | "x-user-id"
                | "x-actor-id"
                | "x-auth-request-user"
                | "x-authenticated-user"
                | "x-forwarded-email"
                | "x-agent-id"
                | "x-owner-id"
        ) || (api.trusted_proxy.is_none()
            && (name == "forwarded" || name.starts_with("x-forwarded-")))
        {
            return false;
        }
    }
    let allow = |host: &str| {
        let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
            return false;
        };
        !host.contains('@')
            && (matches!(authority.host(), "localhost" | "127.0.0.1" | "[::1]")
                || api.hosts.iter().any(|h| h.eq_ignore_ascii_case(host)))
    };
    let uri_host = request.uri().authority();
    if uri_host.is_some_and(|a| !allow(a.as_str())) {
        return false;
    }
    let mut hosts = headers.get_all(header::HOST).iter();
    if let Some(host) = hosts.next() {
        if hosts.next().is_some() || !host.to_str().is_ok_and(allow) {
            return false;
        }
    } else if uri_host.is_none() {
        return false;
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    if let Some(origin) = origins.next() {
        if origins.next().is_some()
            || !origin.to_str().is_ok_and(|v| {
                ["127.0.0.1", "localhost"]
                    .iter()
                    .any(|name| v == format!("http://{name}:{}", api.port))
            })
        {
            return false;
        }
    }
    true
}
async fn gate(
    State(api): State<Api>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    if !accepted(&api, peer, &request) {
        return error(StatusCode::FORBIDDEN, "Untrusted host, origin or proxy");
    }
    let request_id = request
        .extensions()
        .get::<crate::telemetry::Correlation>()
        .map(|v| v.0);
    let access = if api.required {
        let secret = bearer(request.headers()).unwrap_or_default().to_owned();
        let auth = api.auth.clone();
        match tokio::task::spawn_blocking(move || auth.authenticate_request(&secret, request_id))
            .await
        {
            Ok(Ok(access)) => access,
            Ok(Err(e)) if e.is::<docketed_storage::auth::MembershipUnavailable>() => {
                return error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Waiting for a directory check",
                );
            }
            Ok(Err(_)) => {
                let mut reply = unauthorized();
                if let Some(issuer) = api
                    .issuer
                    .as_ref()
                    .filter(|_| request.uri().path() == "/mcp")
                {
                    if let Ok(h)=format!("Bearer resource_metadata=\"{issuer}/.well-known/oauth-protected-resource/mcp\"").parse(){
                        reply.headers_mut().insert(header::WWW_AUTHENTICATE,h);
                    }
                }
                return reply;
            }
            Err(_) => {
                return error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Authentication unavailable",
                )
            }
        }
    } else {
        // Do not silently run a named client with broader anonymous privileges.
        if request.headers().contains_key(header::AUTHORIZATION) {
            return unauthorized();
        }
        let mut access = Access::local(Caller::Agent.into());
        access.request_id = request_id;
        let auth = api.auth.clone();
        let checked = access.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || auth.revalidate(&checked)).await,
            Ok(Ok(()))
        ) {
            return unauthorized();
        }
        access
    };
    if access.mcp_only && request.uri().path() != "/mcp" {
        return error(StatusCode::FORBIDDEN, "This credential is for MCP only");
    }
    if request.uri().path() != "/api/v1/auth" {
        request.headers_mut().remove(header::AUTHORIZATION);
    }
    crate::telemetry::record_actor(&request, &access);
    request.extensions_mut().insert(access);
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

async fn execute(task: impl FnOnce() -> anyhow::Result<Value> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(task).await {
        Ok(Ok(value)) => Json(if value.is_array() {
            json!({"items":value})
        } else {
            value
        })
        .into_response(),
        Ok(Err(e)) => {
            let status = if e.is::<Conflict>() {
                StatusCode::CONFLICT
            } else if e.is::<Forbidden>() {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, Json(fault(&e))).into_response()
        }
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "Operation unavailable"),
    }
}

async fn operation(
    State(api): State<Api>,
    Extension(access): Extension<Access>,
    input: Result<Json<Operation>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(Json(op)) = input else {
        return error(StatusCode::BAD_REQUEST, "Invalid operation payload");
    };
    execute(move || api.service.run_with(op, &access)).await
}
async fn manage(
    State(api): State<Api>,
    Extension(access): Extension<Access>,
    headers: HeaderMap,
    input: Result<Json<Manage>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Some(secret) = bearer(&headers).map(str::to_owned) else {
        return unauthorized();
    };
    let Ok(Json(op)) = input else {
        return error(StatusCode::BAD_REQUEST, "Invalid management payload");
    };
    execute(move || api.auth.manage_request(&secret, op, access.request_id)).await
}
async fn whoami(Extension(access): Extension<Access>) -> Json<Access> {
    Json(access)
}

pub(crate) fn router(
    settings: &Settings,
    service: Arc<Service>,
    auth: Arc<dyn AuthStore>,
    shutdown: CancellationToken,
    changes: tokio::sync::broadcast::Sender<docketed_storage::Change>,
    oidc: Router,
    issuer: Option<String>,
) -> Router {
    let events = crate::events::Events {
        service: service.clone(),
        auth: auth.clone(),
        shutdown: shutdown.clone(),
        changes,
    };
    let api = Api {
        service: service.clone(),
        auth,
        required: !settings.allow_unauthenticated,
        trusted_proxy: settings.trusted_proxy,
        hosts: settings.allowed_hosts.clone(),
        port: settings.bind.port(),
        issuer,
    };
    let protected = Router::new()
        .route(
            "/api/v1/capabilities",
            get(|| async {
                Json(json!({"api_version":1, "version":env!("CARGO_PKG_VERSION"),
                "capabilities":["operations","events","whoami","auth","my_agents","audit","shared_views","dashboards","pull_requests"]}))
            }),
        )
        .route("/api/v1/operations", post(operation))
        .route("/api/v1/auth", post(manage))
        .route("/api/v1/whoami", get(whoami))
        .with_state(api.clone())
        .merge(
            Router::new()
                .route("/api/v1/events", get(crate::events::subscribe))
                .with_state(events),
        )
        .merge(docketed_mcp::server_router(
            service,
            api.port,
            api.hosts.clone(),
            shutdown,
            api.required,
        ))
        .layer(middleware::from_fn_with_state(api.clone(), gate));
    // Scope the browser middleware to its own endpoints. Applying a generic
    // layer here also wraps the merged fallback, even on a server without SSO.
    if !oidc.has_routes() {
        return protected;
    }
    protected.merge(oidc.route_layer(middleware::from_fn_with_state(api, login_gate)))
}

async fn login_gate(
    State(api): State<Api>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if !api.required
        || !accepted(&api, peer, &request)
        || request.headers().contains_key(header::AUTHORIZATION)
        || request.headers().contains_key(header::ORIGIN)
    {
        return error(StatusCode::FORBIDDEN, "Untrusted sign-in request");
    }
    let mut response = next.run(request).await;
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ] {
        response
            .headers_mut()
            .insert(name, header::HeaderValue::from_static(value));
    }
    response
}
