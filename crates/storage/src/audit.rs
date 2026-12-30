//! Audit metadata is derived from a typed action, never from its serialized
//! payload or error text. This keeps free text and bearer secrets out of audit.
use docketed_core::model::Operation;
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuditFilter {
    pub action: Option<String>,
    pub identity: Option<String>,
    pub resource: Option<String>,
    pub outcome: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub before: Option<i64>,
    pub limit: Option<i64>,
}

pub struct Activity {
    pub action: &'static str,
    pub resource: Option<String>,
    pub mutation: bool,
}

impl Activity {
    pub fn from_operation(op: &Operation) -> Self {
        use Operation::*;
        let (action, resource, mutation): (_, Option<&str>, _) = match op {
            ListProjects => ("list_projects", None, false),
            ListUsers => ("list_users", None, false),
            ListSavedViews => ("list_saved_views", None, false),
            ListDashboards => ("list_dashboards", None, false),
            SaveDashboard(p) => ("save_dashboard", p.id.as_deref(), true),
            DeleteDashboard(p) => ("delete_dashboard", Some(&p.id), true),
            RunSavedView(p) => ("run_saved_view", Some(&p.id), false),
            ListLabels => ("list_labels", None, false),
            ListTargetVersions => ("list_target_versions", None, false),
            SearchTickets(p) => ("search_tickets", p.project.as_deref(), false),
            AggregateTickets(p) => ("aggregate_tickets", p.search.project.as_deref(), false),
            ValidateQuery(_) => ("validate_query", None, false),
            GetTicket(p) => ("get_ticket", Some(&p.id), false),
            SaveIdentity(p) => ("save_identity", p.id.as_deref(), true),
            SaveView(p) => ("save_view", p.id.as_deref(), true),
            DeleteView(p) => ("delete_view", Some(&p.id), true),
            AddProject(p) => ("add_project", Some(&p.prefix), true),
            CreateTicket(p) => ("create_ticket", Some(&p.project), true),
            UpdateTicket(p) => ("update_ticket", Some(&p.id), true),
            AssignTicket(p) => ("assign_ticket", Some(&p.id), true),
            UnassignTicket(p) => ("unassign_ticket", Some(&p.id), true),
            AddNote(p) => ("add_note", Some(&p.id), true),
            LinkTickets(p) => ("link_tickets", Some(&p.id), true),
            UnlinkTickets(p) => ("unlink_tickets", Some(&p.id), true),
            Review(p) => ("review", Some(&p.id), true),
        };
        Self {
            action,
            resource: resource.filter(|s| s.len() <= 32).map(str::to_owned),
            mutation,
        }
    }
    pub fn cause(error: Option<&anyhow::Error>) -> &'static str {
        match error {
            None => "ok",
            Some(e) if e.is::<crate::auth::Forbidden>() => "denied",
            Some(e) if e.is::<docketed_core::Conflict>() => "conflict",
            Some(_) => "error",
        }
    }
}
