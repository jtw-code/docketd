mod api;
mod archive;
mod config;
mod enroll;
mod events;
mod oauth;
mod oidc;
mod telemetry;
mod tls;

use anyhow::{Context, Result};
use config::{DatabaseProvider, Settings};
use docketed_storage::{auth::AuthStore, Service};
use std::{env, future::IntoFuture, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

fn open_provider(settings: &Settings) -> Result<Arc<docketed_sqlite::SqliteStore>> {
    match settings.provider {
        DatabaseProvider::Sqlite => Ok(Arc::new(
            docketed_sqlite::SqliteStore::open(&settings.database).with_context(|| {
                format!(
                    "Cannot open SQLite database {}",
                    settings.database.display()
                )
            })?,
        )),
    }
}

#[cfg(unix)]
fn shutdown_signal() -> Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {},
            _ = interrupt.recv() => {},
        }
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> Result<impl std::future::Future<Output = ()>> {
    Ok(async {
        if tokio::signal::ctrl_c().await.is_err() {
            tracing::error!(target:"docketed",event="signal_error");
        }
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .ok()
                .context("Arguments must be valid UTF-8")
        })
        .collect::<Result<Vec<_>>>()?;
    match args.first().map(String::as_str) {
        Some("enroll") => return enroll::run(&args[1..]),
        Some(command @ ("backup" | "verify" | "restore")) => {
            return archive::run(command, &args[1..]);
        }
        Some("--help" | "-h") => {
            println!("{}", config::USAGE);
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("docketed-server {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let settings = Settings::load(args)?;
    telemetry::init(&settings.log_level, &settings.log_format)?;
    let signal = shutdown_signal().context("Cannot register shutdown signal handler")?;
    let address = settings.bind;
    let tls = match &settings.tls {
        Some((cert, key)) => Some(tls::load(cert, key).await?),
        None => None,
    };
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("Cannot bind {address}"))?;
    let provider = Arc::new(telemetry::Observed(open_provider(&settings)?));
    let enrolled = provider.enrolled()?;
    anyhow::ensure!(
        !enrolled || !settings.allow_unauthenticated,
        "Cannot start an enrolled workspace without authentication"
    );
    anyhow::ensure!(enrolled || settings.allow_unauthenticated,"Enroll the first administrator or explicitly choose --allow-unauthenticated for an isolated test workspace");
    let oidc = oidc::router(&settings, provider.clone())?;
    let (oauth, issuer) = oauth::router(&settings, provider.clone())?;
    let oidc = oidc.merge(oauth);
    let (changes, _) = tokio::sync::broadcast::channel(256);
    let publish = changes.clone();
    let store = Arc::new(Service::shared(provider.clone(), move |change| {
        let _ = publish.send(change);
    }));
    let sessions = CancellationToken::new();
    telemetry::start_management(settings.management_bind, store.clone(), sessions.clone()).await?;
    let router = api::router(
        &settings,
        store,
        provider,
        sessions.clone(),
        changes,
        oidc,
        issuer,
    )
    .layer(axum::middleware::from_fn(telemetry::http));
    tracing::info!(target:"docketed",event="listening",%address,authenticated=enrolled,tls=tls.is_some());
    if let Some(config) = tls {
        return tls::serve(listener, router, config, signal, sessions).await;
    }
    let stop = CancellationToken::new();
    let server = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(stop.clone().cancelled_owned())
    .into_future();
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => return Ok(result?),
        _ = signal => {}
    }
    tracing::info!(target:"docketed",event="draining");
    stop.cancel();
    // Give ordinary requests time to respond before ending long-lived SSE
    // sessions. Tokio waits for started spawn_blocking storage workers when
    // main returns, even if the HTTP client disconnected during shutdown.
    if let Ok(result) = tokio::time::timeout(Duration::from_secs(2), &mut server).await {
        return Ok(result?);
    }
    sessions.cancel();
    match tokio::time::timeout(Duration::from_secs(3), server).await {
        Ok(result) => result?,
        Err(_) => tracing::warn!(target:"docketed",event="drain_timeout"),
    }
    Ok(())
}
