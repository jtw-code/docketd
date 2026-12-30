//! Server-only instrumentation. Request inputs, clients' request IDs, response
//! bodies, secrets and raw errors never enter the logging or metrics APIs.
mod metrics;
mod provider;
pub(crate) use provider::Observed;

use anyhow::{bail, Context, Result};
use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::Response,
    routing::get,
    Router,
};
use docketed_storage::{auth::Access, Service};
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{filter::filter_fn, layer::SubscriberExt, Layer};

pub(crate) fn init(level: &str, format: &str) -> Result<()> {
    let level = level
        .parse::<LevelFilter>()
        .context("Expected trace, debug, info, warn, error or off")?;
    // Do not enable framework traces: HTTP and MCP libraries may include
    // untrusted headers, methods, URIs or payloads in their debug events.
    let allowed = filter_fn(move |meta| meta.target() == "docketed" && *meta.level() <= level);
    let fmt = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_ansi(false)
        .with_target(false);
    let registry = tracing_subscriber::registry();
    match format {
        "text" => tracing::subscriber::set_global_default(registry.with(fmt.with_filter(allowed)))?,
        "json" => tracing::subscriber::set_global_default(
            registry.with(fmt.json().flatten_event(true).with_filter(allowed)),
        )?,
        _ => bail!("Expected text or json log format"),
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct Correlation(pub u128);

#[derive(Clone, Default)]
struct RequestActor(Arc<OnceLock<String>>);

pub(crate) fn record_actor(request: &Request, access: &Access) {
    let id = &access.actor.id;
    if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Some(actor) = request.extensions().get::<RequestActor>() {
            let _ = actor.0.set(id.clone());
        }
    }
}

fn route(path: &str) -> &'static str {
    match path {
        "/api/v1/capabilities" => "capabilities",
        "/api/v1/operations" => "operations",
        "/api/v1/auth" => "auth",
        "/api/v1/oidc/start"
        | "/api/v1/oidc/authorize"
        | "/api/v1/oidc/callback"
        | "/api/v1/oidc/finish"
        | "/api/v1/oidc/cancel" => "oidc",
        "/api/v1/whoami" => "whoami",
        "/api/v1/events" => "events",
        "/mcp" => "mcp",
        _ => "other",
    }
}

pub(crate) async fn http(mut request: Request, next: Next) -> Response {
    let start = Instant::now();
    let route = route(request.uri().path());
    let actor = RequestActor::default();
    request.extensions_mut().insert(actor.clone());
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        tracing::error!(target:"docketed",event="request_id_unavailable");
        return Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Default::default())
            .unwrap();
    }
    let id = u128::from_be_bytes(bytes);
    request.extensions_mut().insert(Correlation(id));
    if route == "mcp" {
        let tool_actor = actor.clone();
        let observer = docketed_mcp::ToolObserver(Arc::new(move |duration, failed, conflict| {
            metrics::mcp(duration, failed);
            let outcome = if conflict {
                "conflict"
            } else if failed {
                "error"
            } else {
                "ok"
            };
            let actor_id = tool_actor.0.get().map(String::as_str);
            tracing::info!(
                target: "docketed", event = "mcp_tool", request_id = %format_args!("{id:032x}"),
                actor_id, outcome, duration_ms = duration.as_secs_f64() * 1000.0
            );
        }));
        request.extensions_mut().insert(observer);
    }
    let mut response = next.run(request).await;
    let elapsed = start.elapsed();
    let status = response.status();
    metrics::http(elapsed, status);
    let request_id = format!("{id:032x}");
    response.headers_mut().insert(
        "x-request-id",
        HeaderValue::from_str(&request_id).expect("hex ID"),
    );
    let actor_id = actor.0.get().map(String::as_str);
    macro_rules! report {
        ($level:expr, $outcome:literal) => {
            tracing::event!(
                target: "docketed", $level, event = "http_request", request_id, actor_id,
                route, status = status.as_u16(), outcome = $outcome,
                duration_ms = elapsed.as_secs_f64() * 1000.0
            );
        };
    }
    if status.is_server_error() {
        report!(tracing::Level::ERROR, "error");
    } else if status.is_client_error() {
        report!(tracing::Level::WARN, "rejected");
    } else {
        report!(tracing::Level::INFO, "ok");
    }
    response
}

#[derive(Clone)]
struct Readiness {
    service: Arc<Service>,
    permit: Arc<Semaphore>,
}

async fn ready(State(state): State<Readiness>) -> (StatusCode, &'static str) {
    // Keep at most one blocked probe alive. A timeout cannot cancel SQLite
    // work that has already started on the blocking thread pool.
    let Ok(permit) = state.permit.try_acquire_owned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "not ready\n");
    };
    let probe = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        state.service.reviews()
    });
    match tokio::time::timeout(Duration::from_secs(1), probe).await {
        Ok(Ok(Ok(_))) => (StatusCode::OK, "ready\n"),
        _ => {
            tracing::warn!(target:"docketed",event="storage_not_ready");
            (StatusCode::SERVICE_UNAVAILABLE, "not ready\n")
        }
    }
}

pub(crate) async fn start_management(
    bind: Option<SocketAddr>,
    service: Arc<Service>,
    shutdown: CancellationToken,
) -> Result<()> {
    let Some(bind) = bind else { return Ok(()) };
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .context("Cannot bind management listener")?;
    let app = Router::new()
        .route("/health", get(|| async { "ok\n" }))
        .route("/ready", get(ready))
        .route("/metrics", get(metrics::render))
        .with_state(Readiness {
            service,
            permit: Arc::new(Semaphore::new(1)),
        });
    tracing::info!(target:"docketed",event="management_listening",address=%listener.local_addr()?);
    tokio::spawn(async move {
        if axum::serve(listener, app)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .is_err()
        {
            tracing::error!(target:"docketed",event="management_listener_failed");
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn route_names_never_contain_input() {
        assert_eq!(super::route("/mcp"), "mcp");
        assert_eq!(super::route("/api/v1/auth/secret"), "other");
    }
}
