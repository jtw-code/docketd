mod bridge;
use axum::{http::request::Parts, Router};
pub use bridge::{desktop_router, local_digest, Bridge};
use docketed_core::{model::*, Caller};
use docketed_storage::auth::Access;
use docketed_storage::{fault, Service};
use rmcp::handler::server::tool::Extension;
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
/// Per-request completion hook. Only timing and outcome cross this boundary.
#[derive(Clone)]
pub struct ToolObserver(pub Arc<dyn Fn(std::time::Duration, bool, bool) + Send + Sync>);

#[derive(Clone)]
struct Tools {
    store: Arc<Service>,
    authenticated: bool,
    tool_router: ToolRouter<Self>,
}
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {}
impl Tools {
    async fn execute(&self, parts: Parts, op: Operation) -> CallToolResult {
        self.invoke(parts, Some(op)).await
    }
    async fn invoke(&self, parts: Parts, op: Option<Operation>) -> CallToolResult {
        if let Some(target) = parts.extensions.get::<bridge::Upstream>() {
            let result = match op {
                Some(operation) => target.client.run(operation).await,
                None => target.client.whoami().await,
            };
            return match result {
                Ok(value) => CallToolResult::structured(if value.is_array() {
                    json!({"items":value})
                } else {
                    value
                }),
                Err(docketed_client::Error::Conflict(revision)) => {
                    CallToolResult::structured_error(
                        json!({"error":"Revision conflict","current_revision":revision}),
                    )
                }
                Err(error) => CallToolResult::structured_error(json!({"error":error.to_string()})),
            };
        }
        let start = std::time::Instant::now();
        let store = self.store.clone();
        let access = match parts.extensions.get::<Access>() {
            Some(access) => access.clone(),
            None if !self.authenticated => Access::local(Caller::Agent.into()),
            None => {
                return CallToolResult::structured_error(json!({"error":"Authentication required"}))
            }
        };
        let result = tokio::task::spawn_blocking(move || match op {
            Some(operation) => store.run_with(operation, &access),
            None => Ok(json!(access)),
        })
        .await;
        if let Some(observer) = parts.extensions.get::<ToolObserver>() {
            let failed = !matches!(&result, Ok(Ok(_)));
            let conflict = matches!(&result, Ok(Err(e)) if e.is::<docketed_core::Conflict>());
            (observer.0)(start.elapsed(), failed, conflict);
        }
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
        description = "List the workspace available on this connection. All ticket, project and query tools are bound to this workspace. Use a separate connection to change workspaces."
    )]
    async fn list_workspaces(&self, Extension(parts): Extension<Parts>) -> CallToolResult {
        let id = parts
            .extensions
            .get::<bridge::Upstream>()
            .map(|t| t.workspace.as_str())
            .unwrap_or(if self.authenticated {
                "server"
            } else {
                "local"
            });
        CallToolResult::structured(json!({"items":[{"id":id}]}))
    }
    #[tool(
        description = "Check the effective caller and owner, role, project scope and expiration for this connection. No credential secrets are returned."
    )]
    async fn whoami(&self, Extension(parts): Extension<Parts>) -> CallToolResult {
        self.invoke(parts, None).await
    }

    #[tool(
        description = "Create a project with a display name and a permanent unique prefix of 1–12 uppercase letters. Returns name and prefix. Use list_projects first to check for an existing project."
    )]
    async fn create_project(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<Project>,
    ) -> CallToolResult {
        self.execute(parts, Operation::AddProject(p)).await
    }
    #[tool(
        description = "List owned and shared searches visible to the current user, including IDs, owners, names, pins, scope, ordering and original DQL."
    )]
    async fn list_saved_views(&self, Extension(parts): Extension<Parts>) -> CallToolResult {
        self.execute(parts, Operation::ListSavedViews).await
    }
    #[tool(
        description = "Run a saved view by id with optional limit (1–100) and offset. Relative dates are evaluated now. Errors leave the saved view unchanged."
    )]
    async fn run_saved_view(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<RunSavedView>,
    ) -> CallToolResult {
        self.execute(parts, Operation::RunSavedView(p)).await
    }
    #[tool(
        description = "List people and agents. Identify an agent by its stable id, owner_id and optional instance. Inactive identities are retained for history."
    )]
    async fn list_users(&self, Extension(parts): Extension<Parts>) -> CallToolResult {
        self.execute(parts, Operation::ListUsers).await
    }
    #[tool(description = "List project names and prefixes. Use a prefix as project.")]
    async fn list_projects(&self, Extension(parts): Extension<Parts>) -> CallToolResult {
        self.execute(parts, Operation::ListProjects).await
    }
    #[tool(
        description = "Optional dql is ANDed with all filters. DQL ORDER BY overrides sort before pagination. Check syntax with validate_query. Search by ID or partial words. Quote phrases, use prefix* for word starts, or match_any for OR. Filters include assignee_id (empty for unassigned), creator_id, contributor_id, target_version (SemVer or empty string for unscheduled), priority, open_only, note_kind (work, research, review, status, link, assignment), author (agent, human), has_links (source URLs), commits, and inclusive updated_from / updated_to dates (YYYY-MM-DD UTC). Sort by relevance, updated, created, priority, status, title, id, project, target_version or revision. Limit 1–100."
    )]
    async fn search_tickets(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<Search>,
    ) -> CallToolResult {
        self.execute(parts, Operation::SearchTickets(p)).await
    }
    #[tool(
        description = "Validate DQL without running it. Returns valid or an error with UTF-8 byte offsets start and end (exclusive). Example: priority = High AND updated < -7d ORDER BY updated ASC."
    )]
    async fn validate_query(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<ValidateQuery>,
    ) -> CallToolResult {
        self.execute(parts, Operation::ValidateQuery(p)).await
    }
    #[tool(
        description = "Count all matching tickets for a search, optionally group_by project, status, priority, creator, assignee, day, week or month (UTC creation dates). Ignores sorting and paging. Null keys include unassigned or unknown identity values."
    )]
    async fn aggregate_tickets(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(a): Parameters<Aggregate>,
    ) -> CallToolResult {
        self.execute(parts, Operation::AggregateTickets(a)).await
    }
    #[tool(
        description = "Read body, revision, current ticket links from this ticket’s perspective and latest 20 activity entries. Pass next_before as before for older history."
    )]
    async fn get_ticket(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<Lookup>,
    ) -> CallToolResult {
        self.execute(parts, Operation::GetTicket(p)).await
    }
    #[tool(
        description = "Create a ticket. description accepts plain text or Markdown. Supply an existing project prefix from list_projects. If none exist, call create_project first. Optional target_version is SemVer. Supply pull_request_url (direct HTTPS URL) with optional target_branch. Choose assignee_id from list_users. Defaults to Backlog, Normal. Supply unique request_id for retries."
    )]
    async fn create_ticket(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<Create>,
    ) -> CallToolResult {
        self.execute(parts, Operation::CreateTicket(p)).await
    }
    #[tool(
        description = "Patch fields at expected_revision. Set target_version to a SemVer string or clear it with an empty string. description replaces the body with plain text or Markdown. Status: Backlog, In progress, Blocked, In review, Done. Priority: Low, Normal, High, Urgent. Set pull_request_url (direct HTTPS URL) and optional target_branch at any status. Changing the URL resets the target unless supplied. Empty strings clear them. On transition to Done optionally include commit {repository, hash, branch?}."
    )]
    async fn update_ticket(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<Patch>,
    ) -> CallToolResult {
        self.execute(parts, Operation::UpdateTicket(p)).await
    }
    #[tool(
        description = "Assign a ticket at its expected_revision to a human or agent's stable assignee_id from list_users. The identity and any owner must be active."
    )]
    async fn assign_ticket(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(input): Parameters<Assign>,
    ) -> CallToolResult {
        self.execute(parts, Operation::AssignTicket(input)).await
    }
    #[tool(
        description = "Remove the current assignee at expected_revision. Records a dated assignment change."
    )]
    async fn unassign_ticket(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(input): Parameters<Unassign>,
    ) -> CallToolResult {
        self.execute(parts, Operation::UnassignTicket(input)).await
    }
    #[tool(
        description = "Link existing tickets. Read as id relation target_id, e.g. APP-1 blocked_by API-2. Use id’s expected_revision. The reverse appears automatically. Changes both revisions but not statuses."
    )]
    async fn link_tickets(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<LinkChange>,
    ) -> CallToolResult {
        self.execute(parts, Operation::LinkTickets(p)).await
    }
    #[tool(
        description = "Remove one relationship from both tickets. Supply id, its expected_revision, relation from get_ticket.links, and target_id (the linked ticket’s id)."
    )]
    async fn unlink_tickets(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<LinkChange>,
    ) -> CallToolResult {
        self.execute(parts, Operation::UnlinkTickets(p)).await
    }
    #[tool(
        description = "Append a dated comment without changing the body. kind is work (default), research for findings, or review. urls are optional HTTP(S) sources. Supply unique request_id for retries."
    )]
    async fn add_note(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<Append>,
    ) -> CallToolResult {
        self.execute(parts, Operation::AddNote(p)).await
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
    server_router(store, port, allowed_hosts, shutdown, false)
}

pub fn server_router(
    store: Arc<Service>,
    port: u16,
    allowed_hosts: Vec<String>,
    shutdown: tokio_util::sync::CancellationToken,
    authenticated: bool,
) -> Router {
    transport(store, port, allowed_hosts, shutdown, authenticated, "/mcp")
}

fn transport(
    store: Arc<Service>,
    port: u16,
    allowed_hosts: Vec<String>,
    shutdown: tokio_util::sync::CancellationToken,
    authenticated: bool,
    path: &str,
) -> Router {
    let mut config = StreamableHttpServerConfig::default().with_allowed_origins([
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ]);
    // Authenticated clients re-establish their identity on each request.
    // No shared resumable session can carry a previous caller's identity.
    config.stateful_mode = !authenticated;
    config.cancellation_token = shutdown;
    config.allowed_hosts.extend(allowed_hosts);
    let service = StreamableHttpService::new(
        move || {
            Ok(Tools {
                store: store.clone(),
                authenticated,
                tool_router: Tools::tool_router(),
            })
        },
        Arc::new(LocalSessionManager::default()),
        config,
    );
    Router::new().route_service(path, service)
}

pub async fn start(
    store: Arc<Service>,
    address: SocketAddr,
) -> anyhow::Result<tokio::task::JoinHandle<()>> {
    start_desktop(store, address, Arc::new(Bridge::default())).await
}

pub async fn start_desktop(
    store: Arc<Service>,
    address: SocketAddr,
    bridge: Arc<Bridge>,
) -> anyhow::Result<tokio::task::JoinHandle<()>> {
    let listener = tokio::net::TcpListener::bind(address).await?;
    let router = desktop_router(store, address.port(), bridge);
    Ok(tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("{e}");
        }
    }))
}
