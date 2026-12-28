use crate::{model::*, storage::Store};
use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    Router,
};
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::CallToolResult,
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpService,
    },
    ServerHandler,
};
use serde_json::json;
use std::{fs, io::Write, path::Path, sync::Arc};
use subtle::ConstantTimeEq;

pub const ADDRESS: &str = "127.0.0.1:47831";
#[derive(Clone)]
struct Tools {
    store: Arc<Store>,
    tool_router: ToolRouter<Self>,
}
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {}
impl Tools {
    async fn execute(&self, op: Operation) -> CallToolResult {
        let store = self.store.clone();
        let result = tokio::task::spawn_blocking(move || store.run(op, "agent")).await;
        match result {
            Ok(Ok(v)) => {
                CallToolResult::structured(if v.is_array() { json!({"items":v}) } else { v })
            }
            Ok(Err(e)) => {
                let message = e.to_string();
                let mut error = json!({"error":message});
                if let Some(rev) = e.downcast_ref::<crate::storage::Conflict>() {
                    error["current_revision"] = json!(rev.0);
                }
                CallToolResult::structured_error(error)
            }
            Err(_) => CallToolResult::structured_error(json!({"error":"Storage worker failed"})),
        }
    }
}
#[tool_router]
impl Tools {
    #[tool(description = "List project names and prefixes. Use a prefix as project.")]
    async fn list_projects(&self) -> CallToolResult {
        self.execute(Operation::ListProjects).await
    }
    #[tool(
        description = "Search IDs or text including research and closed work. Quote phrases or use prefix*. Omit query for recent tickets. Limit 1–100."
    )]
    async fn search_tickets(&self, Parameters(p): Parameters<Search>) -> CallToolResult {
        self.execute(Operation::SearchTickets(p)).await
    }
    #[tool(
        description = "Read body, revision and latest 20 comments and status changes. Pass next_before as before for older history."
    )]
    async fn get_ticket(&self, Parameters(p): Parameters<Lookup>) -> CallToolResult {
        self.execute(Operation::GetTicket(p)).await
    }
    #[tool(
        description = "Create a ticket. description is the plain text body. Defaults to DKT, Backlog, Normal. Supply unique request_id for retries."
    )]
    async fn create_ticket(&self, Parameters(p): Parameters<Create>) -> CallToolResult {
        self.execute(Operation::CreateTicket(p)).await
    }
    #[tool(
        description = "Patch fields at expected_revision. description replaces the body. Status: Backlog, In progress, Blocked, In review, Done. Priority: Low, Normal, High, Urgent. On transition to Done optionally include commit {repository, hash, branch?}."
    )]
    async fn update_ticket(&self, Parameters(p): Parameters<Patch>) -> CallToolResult {
        self.execute(Operation::UpdateTicket(p)).await
    }
    #[tool(
        description = "Append a dated comment without changing the body. kind is work (default), research for findings, or review. urls are optional HTTP(S) sources. Supply unique request_id for retries."
    )]
    async fn add_note(&self, Parameters(p): Parameters<Append>) -> CallToolResult {
        self.execute(Operation::AddNote(p)).await
    }
}

pub fn token(path: &Path) -> anyhow::Result<String> {
    if path.exists() {
        let value = fs::read_to_string(path)?;
        anyhow::ensure!(
            value.len() == 64 && value.bytes().all(|v| v.is_ascii_hexdigit()),
            "Invalid token file"
        );
        return Ok(value);
    }
    let value = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(value.as_bytes())?;
    Ok(value)
}
async fn authorize(
    req: Request,
    next: Next,
    expected: Arc<String>,
) -> Result<Response, StatusCode> {
    let headers = req.headers();
    if headers.get("host").map(|v| v.as_bytes()) != Some(ADDRESS.as_bytes())
        || headers
            .get_all("origin")
            .iter()
            .any(|o| o != "http://127.0.0.1:47831")
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let auth = headers
        .get("authorization")
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !bool::from(auth.as_bytes().ct_eq(expected.as_bytes())) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(req).await)
}
pub async fn start(
    store: Arc<Store>,
    secret: String,
) -> anyhow::Result<tokio::task::JoinHandle<()>> {
    let listener = tokio::net::TcpListener::bind(ADDRESS).await?;
    let auth = Arc::new(format!("Bearer {secret}"));
    let service = StreamableHttpService::new(
        move || {
            Ok(Tools {
                store: store.clone(),
                tool_router: Tools::tool_router(),
            })
        },
        Arc::new(LocalSessionManager::default()),
        Default::default(),
    );
    let router = Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(move |req, next| {
            authorize(req, next, auth.clone())
        }));
    Ok(tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("{e}");
        }
    }))
}
