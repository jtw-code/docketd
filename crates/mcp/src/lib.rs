use axum::Router;
use docketd_core::{model::*, Caller};
use docketd_storage::{fault, Service};
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::CallToolResult,
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ServerHandler,
};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;

pub const ADDRESS: &str = "127.0.0.1:47831";
#[derive(Clone)]
struct Tools {
    store: Arc<Service>,
    tool_router: ToolRouter<Self>,
}
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {}
impl Tools {
    async fn execute(&self, op: Operation) -> CallToolResult {
        let store = self.store.clone();
        let result = tokio::task::spawn_blocking(move || store.run(op, Caller::Agent)).await;
        match result {
            Ok(Ok(v)) => {
                CallToolResult::structured(if v.is_array() { json!({"items":v}) } else { v })
            }
            Ok(Err(e)) => CallToolResult::structured_error(fault(&e)),
            Err(_) => CallToolResult::structured_error(json!({"error":"Storage worker failed"})),
        }
    }
}
#[tool_router]
impl Tools {
    #[tool(
        description = "Create a project with a display name and a permanent unique prefix of 1–12 uppercase letters. Returns name and prefix. Use list_projects first to check for an existing project."
    )]
    async fn create_project(&self, Parameters(p): Parameters<Project>) -> CallToolResult {
        self.execute(Operation::AddProject(p)).await
    }
    #[tool(
        description = "List the current user's saved searches, including their IDs, names, pins, scope, ordering and original DQL."
    )]
    async fn list_saved_views(&self) -> CallToolResult {
        self.execute(Operation::ListSavedViews).await
    }
    #[tool(
        description = "Run a saved view by id with optional limit (1–100) and offset. Relative dates are evaluated now. Errors leave the saved view unchanged."
    )]
    async fn run_saved_view(&self, Parameters(p): Parameters<RunSavedView>) -> CallToolResult {
        self.execute(Operation::RunSavedView(p)).await
    }
    #[tool(
        description = "List people and agents. Identify an agent by its stable id, owner_id and optional instance. Inactive identities are retained for history."
    )]
    async fn list_users(&self) -> CallToolResult {
        self.execute(Operation::ListUsers).await
    }
    #[tool(description = "List project names and prefixes. Use a prefix as project.")]
    async fn list_projects(&self) -> CallToolResult {
        self.execute(Operation::ListProjects).await
    }
    #[tool(
        description = "Optional dql is ANDed with all filters. DQL ORDER BY overrides sort before pagination. Check syntax with validate_query. Search by ID or partial words. Quote phrases, use prefix* for word starts, or match_any for OR. Filters include assignee_id (empty for unassigned), creator_id, contributor_id, target_version (SemVer or empty string for unscheduled), priority, open_only, note_kind (work, research, review, status, link, assignment), author (agent, human), has_links (source URLs), commits, and inclusive updated_from / updated_to dates (YYYY-MM-DD UTC). Sort by relevance, updated, created, priority, status, title, id, project, target_version or revision. Limit 1–100."
    )]
    async fn search_tickets(&self, Parameters(p): Parameters<Search>) -> CallToolResult {
        self.execute(Operation::SearchTickets(p)).await
    }
    #[tool(
        description = "Validate DQL without running it. Returns valid or an error with UTF-8 byte offsets start and end (exclusive). Example: priority = High AND updated < -7d ORDER BY updated ASC."
    )]
    async fn validate_query(&self, Parameters(p): Parameters<ValidateQuery>) -> CallToolResult {
        self.execute(Operation::ValidateQuery(p)).await
    }
    #[tool(
        description = "Count all matching tickets for a search, optionally group_by project, status, priority, creator, assignee, day, week or month (UTC creation dates). Ignores sorting and paging. Null keys include unassigned or unknown identity values."
    )]
    async fn aggregate_tickets(&self, Parameters(a): Parameters<Aggregate>) -> CallToolResult {
        self.execute(Operation::AggregateTickets(a)).await
    }
    #[tool(
        description = "Read body, revision, current ticket links from this ticket’s perspective and latest 20 activity entries. Pass next_before as before for older history."
    )]
    async fn get_ticket(&self, Parameters(p): Parameters<Lookup>) -> CallToolResult {
        self.execute(Operation::GetTicket(p)).await
    }
    #[tool(
        description = "Create a ticket. description accepts plain text or Markdown. Supply an existing project prefix from list_projects. If none exist, call create_project first. Optional target_version is SemVer. Choose assignee_id from list_users. Defaults to Backlog, Normal. Supply unique request_id for retries."
    )]
    async fn create_ticket(&self, Parameters(p): Parameters<Create>) -> CallToolResult {
        self.execute(Operation::CreateTicket(p)).await
    }
    #[tool(
        description = "Patch fields at expected_revision. Set target_version to a SemVer string or clear it with an empty string. description replaces the body with plain text or Markdown. Status: Backlog, In progress, Blocked, In review, Done. Priority: Low, Normal, High, Urgent. On transition to Done optionally include commit {repository, hash, branch?}."
    )]
    async fn update_ticket(&self, Parameters(p): Parameters<Patch>) -> CallToolResult {
        self.execute(Operation::UpdateTicket(p)).await
    }
    #[tool(
        description = "Assign a ticket at its expected_revision to a human or agent's stable assignee_id from list_users. The identity and any owner must be active."
    )]
    async fn assign_ticket(&self, Parameters(input): Parameters<Assign>) -> CallToolResult {
        self.execute(Operation::AssignTicket(input)).await
    }
    #[tool(
        description = "Remove the current assignee at expected_revision. Records a dated assignment change."
    )]
    async fn unassign_ticket(&self, Parameters(input): Parameters<Unassign>) -> CallToolResult {
        self.execute(Operation::UnassignTicket(input)).await
    }
    #[tool(
        description = "Link existing tickets. Read as id relation target_id, e.g. APP-1 blocked_by API-2. Use id’s expected_revision. The reverse appears automatically. Changes both revisions but not statuses."
    )]
    async fn link_tickets(&self, Parameters(p): Parameters<LinkChange>) -> CallToolResult {
        self.execute(Operation::LinkTickets(p)).await
    }
    #[tool(
        description = "Remove one relationship from both tickets. Supply id, its expected_revision, relation from get_ticket.links, and target_id (the linked ticket’s id)."
    )]
    async fn unlink_tickets(&self, Parameters(p): Parameters<LinkChange>) -> CallToolResult {
        self.execute(Operation::UnlinkTickets(p)).await
    }
    #[tool(
        description = "Append a dated comment without changing the body. kind is work (default), research for findings, or review. urls are optional HTTP(S) sources. Supply unique request_id for retries."
    )]
    async fn add_note(&self, Parameters(p): Parameters<Append>) -> CallToolResult {
        self.execute(Operation::AddNote(p)).await
    }
}

pub fn router(store: Arc<Service>, port: u16, allowed_hosts: Vec<String>) -> Router {
    router_with_shutdown(store, port, allowed_hosts, Default::default())
}

pub fn router_with_shutdown(
    store: Arc<Service>,
    port: u16,
    allowed_hosts: Vec<String>,
    shutdown: tokio_util::sync::CancellationToken,
) -> Router {
    let mut config = StreamableHttpServerConfig::default().with_allowed_origins([
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ]);
    config.cancellation_token = shutdown;
    config.allowed_hosts.extend(allowed_hosts);
    let service = StreamableHttpService::new(
        move || {
            Ok(Tools {
                store: store.clone(),
                tool_router: Tools::tool_router(),
            })
        },
        Arc::new(LocalSessionManager::default()),
        config,
    );
    Router::new().route_service("/mcp", service)
}

pub async fn start(
    store: Arc<Service>,
    address: SocketAddr,
) -> anyhow::Result<tokio::task::JoinHandle<()>> {
    let listener = tokio::net::TcpListener::bind(address).await?;
    let router = router(store, address.port(), vec![]);
    Ok(tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("{e}");
        }
    }))
}
