use anyhow::{bail, ensure, Context, Result};
use docketd_storage::{Provider, Service};
use std::{net::SocketAddr, path::Path, sync::Arc};

fn open_provider(name: &str, path: &Path) -> Result<Box<dyn Provider>> {
    match name {
        "sqlite" => Ok(Box::new(docketd_sqlite::SqliteStore::open(path)?)),
        _ => bail!("Unsupported database provider {name}"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut bind: SocketAddr = docketd_mcp::ADDRESS.parse()?;
    let mut database = None;
    let mut provider = String::from("sqlite");
    let mut hosts = vec![];
    let mut allow_unauthenticated = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().context("Missing bind address")?.parse()?,
            "--database" => database = Some(args.next().context("Missing SQLite database path")?),
            "--provider" => provider = args.next().context("Missing provider name")?,
            "--allowed-host" => hosts.push(args.next().context("Missing allowed Host")?),
            "--allow-unauthenticated" => allow_unauthenticated = true,
            "--help" | "-h" => {
                println!("docketd-server --database PATH [--provider sqlite] [--bind 127.0.0.1:47831] [--allowed-host HOST:PORT] [--allow-unauthenticated]");
                return Ok(());
            }
            _ => bail!("Unknown argument {arg}"),
        }
    }
    ensure!(bind.ip().is_loopback() || allow_unauthenticated, "Non-loopback binding requires --allow-unauthenticated. Use only on an isolated test network.");
    let path = database.context("Supply --database PATH")?;
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let store = Arc::new(Service::new(
        open_provider(&provider, Path::new(&path))?,
        |_| {},
    ));
    let address = listener.local_addr()?;
    eprintln!("Unauthenticated MCP listening on {address}");
    axum::serve(listener, docketd_mcp::router(store, address.port(), hosts)).await?;
    Ok(())
}
