//! Only trusted boundaries construct access contexts. They cannot be deserialized
//! from an operation submitted by a client.
use anyhow::Result;
use docketd_core::model::Actor;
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
pub struct Access {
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
            && self.actor.origin == docketd_core::Caller::Human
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

pub trait AuthStore: Send + Sync {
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
    pub fn view_visible(&self, view: &docketd_core::model::SavedView) -> bool {
        view.owner == self.actor.owner_id
            && (self.projects.is_none()
                || view
                    .search
                    .project
                    .as_deref()
                    .is_some_and(|p| self.can_read(p)))
    }
    pub fn authorize(&self, op: &docketd_core::model::Operation) -> Result<()> {
        use docketd_core::model::Operation::*;
        let allowed = match op {
            ListProjects | ListUsers | ListLabels | ListTargetVersions | SearchTickets(_)
            | AggregateTickets(_) | ValidateQuery(_) | ListSavedViews | RunSavedView(_) => true,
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
                self.projects.is_none()
                    || p.search
                        .project
                        .as_deref()
                        .is_some_and(|p| self.can_read(p))
            }
            DeleteView(_) => true,
        };
        anyhow::ensure!(allowed, Forbidden);
        op.authorize(self.actor.origin)
    }
}
