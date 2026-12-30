use docketed_sqlite::SqliteStore;
use docketed_storage::Service;
use std::{path::Path, sync::Arc};
use tokio::net::TcpListener;

/// Exercise desktop listener lifecycle on an OS-selected, isolated test port.
#[tokio::test]
async fn embedded_listener_releases_port_on_exit() {
    let store = Arc::new(Service::new(
        Box::new(SqliteStore::open(Path::new(":memory:")).unwrap()),
        |_| {},
    ));
    let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = reservation.local_addr().unwrap();
    assert!(docketed_mcp::start(store.clone(), addr).await.is_err());
    drop(reservation);
    let task = docketed_mcp::start(store, addr).await.unwrap();
    assert!(TcpListener::bind(addr).await.is_err());
    task.abort();
    let _ = task.await;
    TcpListener::bind(addr).await.unwrap();
}
