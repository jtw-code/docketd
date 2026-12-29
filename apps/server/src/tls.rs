//! HTTPS for the standalone server. Peer identity comes from the accepted
//! socket. Trust decisions and authentication live in the shared router.
use anyhow::{anyhow, Result};
use axum::Router;
use axum_server::{tls_rustls::RustlsConfig, Handle};
use std::{future::Future, net::SocketAddr, path::Path, time::Duration};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub(crate) async fn load(cert: &Path, key: &Path) -> Result<RustlsConfig> {
    // A malformed PEM can contain secrets. Report the failure category while
    // keeping decoder output, private key bytes and file contents out of logs.
    RustlsConfig::from_pem_file(cert, key).await.map_err(|error| {
        anyhow!(
            "Cannot load TLS credentials ({}). Check the PEM chain, matching unencrypted key and file permissions.",
            error.kind()
        )
    })
}

pub(crate) async fn serve(
    listener: TcpListener,
    router: Router,
    tls: RustlsConfig,
    signal: impl Future<Output = ()>,
    sessions: CancellationToken,
) -> Result<()> {
    let handle = Handle::new();
    let server = axum_server::from_tcp_rustls(listener.into_std()?, tls)?
        .handle(handle.clone())
        .serve(router.into_make_service_with_connect_info::<SocketAddr>());
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => return Ok(result?),
        _ = signal => {}
    }
    // Stop accepting before closing idle SSE sessions. Give already accepted
    // calls the same response window as the HTTP listener.
    handle.graceful_shutdown(Some(Duration::from_secs(5)));
    if let Ok(result) = tokio::time::timeout(Duration::from_secs(2), &mut server).await {
        return Ok(result?);
    }
    sessions.cancel();
    server.await?;
    Ok(())
}
