//! Only trusted boundaries construct access contexts. They cannot be deserialized
//! from an operation submitted by a client.
use anyhow::Result;
use docketed_core::model::{Actor, Dashboard, Identity, SavedView, Search};
use docketed_query::{Expr, Field, Value as Literal};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    Member,
    Viewer,
}

#[derive(Clone, Debug, Serialize)]
pub struct ApprovalInfo {
    pub id: String,
    pub expires_at: i64,
    pub renewable: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Access {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalInfo>,
    #[serde(skip)]
    pub mcp_only: bool,
    #[serde(skip)]
    pub request_id: Option<u128>,
    pub actor: Actor,
    pub role: Role,
    pub projects: Option<Vec<String>>,
    pub write: bool,
    pub create_projects: bool,
    pub credential_id: Option<String>,
    pub expires_at: Option<i64>,
}
impl Access {
    pub fn local(actor: Actor) -> Self {
        Self {
            approval: None,
            mcp_only: false,
            request_id: None,
            actor,
            role: Role::Admin,
            projects: None,
            write: true,
            create_projects: true,
            credential_id: None,
            expires_at: None,
        }
    }
    pub fn admin(&self) -> bool {
        self.role == Role::Admin
            && self.projects.is_none()
            && self.write
            && self.actor.origin == docketed_core::Caller::Human
    }
    pub fn can_read(&self, project: &str) -> bool {
        self.projects
            .as_ref()
            .is_none_or(|projects| projects.iter().any(|p| p == project))
    }
    pub fn can_write(&self) -> bool {
        self.write && self.role != Role::Viewer
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum Manage {
    Whoami,
    MyAgents,
    VerifyConnection {
        id: String,
        credential_id: String,
    },
    InspectConnection {
        request: String,
    },
    ApproveConnection {
        request: String,
        principal_id: String,
        name: String,
        projects: Vec<String>,
        write: bool,
        expires_at: i64,
    },
    RegisterAgent {
        name: String,
        instance: String,
    },
    IssueAgent {
        principal_id: String,
        name: String,
        projects: Vec<String>,
        write: bool,
        expires_at: i64,
    },
    RotateAgent {
        id: String,
    },
    RevokeAgent {
        id: String,
    },
    SignOutEverywhere,
    SetAccessPolicy {
        policy: AccessPolicy,
    },
    SearchAudit {
        #[serde(default)]
        filter: crate::audit::AuditFilter,
    },
    ExportAudit {
        #[serde(default)]
        filter: crate::audit::AuditFilter,
    },
    SetAuditRetention {
        days: i64,
    },
    ListGrants,
    SetGrant {
        user_id: String,
        role: Role,
        projects: Option<Vec<String>>,
        create_projects: bool,
    },
    ListCredentials,
    Issue {
        principal_id: String,
        name: String,
        projects: Option<Vec<String>>,
        write: bool,
        expires_at: i64,
    },
    Rotate {
        id: String,
    },
    Revoke {
        id: String,
    },
    StartSession,
    RenewSession,
    SignOut,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AccessPolicy {
    pub self_service: bool,
    pub human_days: i64,
    pub agent_days: i64,
    pub max_human_days: i64,
    pub max_agent_days: i64,
    pub access_seconds: i64,
    pub idle_days: i64,
}

/// Verified claims from the server's OIDC callback only. Never deserialize
/// this as client input. A missing mapped role is an authenticated denial.
pub struct OidcLogin {
    pub issuer: String,
    pub subject: String,
    pub name: String,
    pub role: Option<Role>,
    pub provision: bool,
    pub expires_at: i64,
    pub issued_at: i64,
}

/// These operations only enter via the server's OAuth protocol handlers.
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub client_id: String,
    pub redirect_uri: String,
    pub owner_id: Option<String>,
    pub agent_id: Option<String>,
}
pub enum OAuth {
    Configure {
        issuer: String,
        clients: Vec<Registration>,
    },
    Begin {
        client: Registration,
        state: String,
        challenge: String,
    },
    Poll {
        request: String,
        cookie: String,
    },
    Exchange {
        client: String,
        redirect: String,
        challenge: String,
        code: String,
    },
    Refresh {
        client: String,
        token: String,
    },
    Revoke {
        client: String,
        token: String,
    },
}

pub enum SyncAction {
    Configure {
        issuer: String,
        enforced: bool,
        profile: String,
        freshness: i64,
    },
    Attach {
        credential: String,
        sealed: Vec<u8>,
    },
    Renew {
        credential: String,
        sealed: Vec<u8>,
        claims: OidcLogin,
    },
    Reconcile {
        subject: String,
        checked: i64,
        role: Option<Role>,
    },
    End {
        credential: String,
    },
}
pub struct SyncJob {
    pub subject: String,
    pub device: Option<(String, Vec<u8>)>,
}

pub trait AuthStore: Send + Sync {
    fn oauth(&self, op: OAuth) -> Result<Value>;
    fn oidc_sync(&self, op: SyncAction) -> Result<()>;
    fn oidc_jobs(&self, devices: bool) -> Result<Vec<SyncJob>>;
    fn configure_oidc(&self, issuer: Option<&str>, enforced: bool) -> Result<()>;
    fn oidc_login(&self, login: OidcLogin, request_id: Option<u128>) -> Result<Value>;
    fn revalidate(&self, access: &Access) -> Result<()>;
    fn enrolled(&self) -> Result<bool>;
    fn enroll(&self, name: &str, secret: &str) -> Result<()>;
    fn authenticate_request(&self, secret: &str, request_id: Option<u128>) -> Result<Access>;
    fn manage_request(&self, secret: &str, op: Manage, request_id: Option<u128>) -> Result<Value>;
    fn authenticate(&self, secret: &str) -> Result<Access> {
        self.authenticate_request(secret, None)
    }
    fn manage(&self, secret: &str, op: Manage) -> Result<Value> {
        self.manage_request(secret, op, None)
    }
}

/// A valid credential is suspended until its owner can be checked again.
/// Clients should retry later without discarding the refresh credential.
#[derive(Debug)]
pub struct MembershipUnavailable;
impl std::fmt::Display for MembershipUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waiting for a directory check")
    }
}
impl std::error::Error for MembershipUnavailable {}

#[derive(Debug)]
pub struct Forbidden;
impl std::fmt::Display for Forbidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Access denied")
    }
}
impl std::error::Error for Forbidden {}

impl Access {
    pub fn ticket_visible(&self, id: &str) -> bool {
        id.split_once('-')
            .is_some_and(|(prefix, _)| self.can_read(&prefix.to_ascii_uppercase()))
    }
    pub fn can_share_views(&self) -> bool {
        self.can_write()
            && self.projects.is_none()
            && self.actor.origin == docketed_core::Caller::Human
    }
    pub fn view_visible(&self, view: &SavedView, visible: &[Identity]) -> bool {
        self.shared_with_caller(&view.owner, &view.shared_with, visible)
            && self.view_search_visible(&view.search, visible)
    }
    pub fn dashboard_visible(&self, dashboard: &Dashboard, visible: &[Identity]) -> bool {
        self.shared_with_caller(&dashboard.owner, &dashboard.shared_with, visible)
            && dashboard.widgets.iter().all(|widget| {
                widget
                    .search
                    .as_ref()
                    .is_none_or(|s| self.view_search_visible(s, visible))
            })
    }
    fn shared_with_caller(&self, owner: &str, recipients: &[String], visible: &[Identity]) -> bool {
        (owner == self.actor.owner_id || recipients.contains(&self.actor.owner_id))
            && (self.projects.is_none() || visible.iter().any(|p| p.id == owner))
    }
    /// A scoped owner can have hidden recipients. Derive the shared flag
    /// before redaction so clients can still disable unsafe edits.
    pub(crate) fn redact_recipients(
        &self,
        owner: &str,
        recipients: &mut Vec<String>,
        visible: &[Identity],
    ) -> bool {
        let shared = !recipients.is_empty();
        if owner != self.actor.owner_id {
            recipients.clear();
        } else if self.projects.is_some() {
            recipients.retain(|id| visible.iter().any(|p| &p.id == id));
        }
        shared
    }
    /// A hard search restriction protects results, but saved search metadata
    /// can itself name other projects, tickets and identities. Check nested
    /// predicates, including negative branches, before exposing that metadata.
    pub fn view_search_visible(&self, search: &Search, visible: &[Identity]) -> bool {
        if self.projects.is_none() {
            return true;
        }
        if !search.project.as_deref().is_some_and(|p| self.can_read(p)) {
            return false;
        }
        for id in [
            &search.assignee_id,
            &search.creator_id,
            &search.contributor_id,
        ]
        .into_iter()
        .flatten()
        {
            if !id.is_empty() && !visible.iter().any(|p| p.id == *id) {
                return false;
            }
        }
        search.dql.as_deref().is_none_or(|dql| {
            docketed_query::parse_for(dql, &self.actor.owner_id, visible).is_ok_and(|q| {
                q.filter
                    .as_ref()
                    .is_none_or(|expr| self.view_expression_visible(expr))
            })
        })
    }
    fn view_expression_visible(&self, expr: &Expr) -> bool {
        match expr {
            Expr::And(items) | Expr::Or(items) => {
                items.iter().all(|e| self.view_expression_visible(e))
            }
            Expr::Not(inner) => self.view_expression_visible(inner),
            Expr::Predicate(p) => p.values.iter().all(|value| match (p.field, value) {
                (Field::Project, Literal::Text(prefix)) => self.can_read(prefix),
                (Field::Id, Literal::Text(id)) => {
                    // Contains predicates can also name just the project or a numeric fragment.
                    let prefix = id.split('-').next().unwrap_or_default();
                    !prefix.bytes().any(|b| b.is_ascii_alphabetic())
                        || self.can_read(&prefix.to_ascii_uppercase())
                }
                _ => true,
            }),
        }
    }
    pub fn authorize(&self, op: &docketed_core::model::Operation) -> Result<()> {
        use docketed_core::model::Operation::*;
        let allowed = match op {
            ListProjects | ListUsers | ListLabels | ListTargetVersions | SearchTickets(_)
            | AggregateTickets(_) | ValidateQuery(_) | ListSavedViews | RunSavedView(_)
            | ListDashboards => true,
            GetTicket(a) => self.ticket_visible(&a.id),
            _ if !self.can_write() => false,
            SaveIdentity(_) => self.admin(),
            AddProject(_) => self.create_projects && self.projects.is_none(),
            CreateTicket(a) => self.can_read(&a.project),
            UpdateTicket(p) => self.ticket_visible(&p.id),
            AddNote(p) => self.ticket_visible(&p.id),
            Review(p) => self.ticket_visible(&p.id),
            AssignTicket(p) => self.ticket_visible(&p.id),
            UnassignTicket(p) => self.ticket_visible(&p.id),
            LinkTickets(p) | UnlinkTickets(p) => {
                self.ticket_visible(&p.id) && self.ticket_visible(&p.target_id)
            }
            SaveView(p) => {
                (self.can_share_views() || p.shared_with.as_ref().is_none_or(Vec::is_empty))
                    && (self.projects.is_none()
                        || p.search
                            .project
                            .as_deref()
                            .is_some_and(|p| self.can_read(p)))
            }
            SaveDashboard(p) => {
                self.can_share_views() || p.shared_with.as_ref().is_none_or(Vec::is_empty)
            }
            DeleteView(_) | DeleteDashboard(_) => true,
        };
        anyhow::ensure!(allowed, Forbidden);
        op.authorize(self.actor.origin)
    }
}
