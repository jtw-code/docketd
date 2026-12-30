//! Only tests/bridge/run.sh launches this listener, on private Docker loopback.
//! The handoff contains disposable credentials and must never be logged.
use anyhow::{ensure, Result};
use docketed_client::Client;
use docketed_mcp::{desktop_router, Bridge};
use docketed_sqlite::SqliteStore;
use docketed_storage::Service;
use serde_json::Value;
use std::{fs, net::SocketAddr, path::Path, sync::Arc, time::Duration};

const REMOTE: &str = "http://127.0.0.1:47831";
const PORT: u16 = 47832;

#[tokio::test]
#[ignore = "needs isolated tests/bridge/run.sh containers"]
async fn desktop_bridge() -> Result<()> {
    let project = std::env::var("DOCKETED_BRIDGE_TEST")?;
    ensure!(
        project
            .strip_prefix("docketed-bridge-")
            .is_some_and(|id| { id.len() == 24 && id.bytes().all(|c| c.is_ascii_hexdigit()) }),
        "use tests/bridge/run.sh"
    );

    let pairs: Value = serde_json::from_slice(&fs::read("/handoff/agents.json")?)?;
    let bridge = Arc::new(Bridge::default());
    for (name, workspace) in [
        ("alice", "team"),
        ("bob", "team"),
        ("alternate", "other"),
        ("human", "team"),
    ] {
        let pair = &pairs[name];
        let client = Client::connect(REMOTE, Some(pair["remote"].as_str().unwrap())).await?;
        let result = bridge
            .register(workspace, pair["local"].as_str().unwrap(), client)
            .await;
        if name == "human" {
            ensure!(
                result.is_err(),
                "accepted a human credential for agent access"
            );
        } else {
            result?;
        }
    }
    let provider = SqliteStore::open(Path::new(":memory:"))?;
    let store = Arc::new(Service::new(Box::new(provider), |_| {}));
    let router = desktop_router(store, PORT, bridge.clone());
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], PORT))).await?;
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    });
    fs::write("/handoff/ready", [])?;
    for _ in 0..1200 {
        ensure!(!server.is_finished(), "desktop listener stopped early");
        if Path::new("/handoff/revoke").exists() {
            bridge.revoke("team", pairs["bob"]["local"].as_str().unwrap());
            fs::write("/handoff/revoked", [])?;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    ensure!(
        Path::new("/handoff/revoked").exists(),
        "timed out waiting for local revocation"
    );
    for _ in 0..300 {
        if Path::new("/handoff/done").exists() {
            server.abort();
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    anyhow::bail!("timed out waiting for SDK assertions")
}
