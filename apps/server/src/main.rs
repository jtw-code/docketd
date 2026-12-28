mod archive;
mod config;

use anyhow::{Context, Result};
use config::{DatabaseProvider, Settings};
use docketd_storage::{Provider, Service};
use std::{env, future::IntoFuture, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

fn open_provider(settings: &Settings) -> Result<Box<dyn Provider>> {
    match settings.provider {
        DatabaseProvider::Sqlite => Ok(Box::new(
            docketd_sqlite::SqliteStore::open(&settings.database).with_context(|| {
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
        if let Err(error) = tokio::signal::ctrl_c().await {
            eprintln!("Failed to listen for Ctrl+C: {error}");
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
        Some(command @ ("backup" | "verify" | "restore")) => {
            return archive::run(command, &args[1..]);
        }
        Some("--help" | "-h") => {
            println!("{}", config::USAGE);
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("docketd-server {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let settings = Settings::load(args)?;
    let signal = shutdown_signal().context("Cannot register shutdown signal handler")?;
    let address = settings.bind;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("Cannot bind {address}"))?;
    let store = Arc::new(Service::new(open_provider(&settings)?, |_| {}));
    let sessions = CancellationToken::new();
    let router = docketd_mcp::router_with_shutdown(
        store,
        address.port(),
        settings.allowed_hosts,
        sessions.clone(),
    );
    let stop = CancellationToken::new();
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(stop.clone().cancelled_owned())
        .into_future();
    tokio::pin!(server);
    eprintln!("Unauthenticated MCP listening on {address}");
    tokio::select! {
        result = &mut server => return Ok(result?),
        _ = signal => {}
    }
    eprintln!("Stopping MCP listener and draining pending writes");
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
        Err(_) => eprintln!("HTTP drain timeout, closing remaining connections"),
    }
    Ok(())
}
