//! Application operations and storage contracts shared by every transport.
pub mod audit;
pub mod auth;
use anyhow::{ensure, Context, Result};
use auth::{Access, Forbidden};
use docketed_core::{model::*, Caller, Conflict};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub trait ProjectRepository {
    fn projects(&self) -> Result<Vec<Project>>;
}
pub trait IdentityRepository {
    fn identities(&self) -> Result<Vec<Identity>>;
    fn visible_users(&self, access: &Access) -> Result<Vec<Identity>>;
}
pub trait ViewRepository {
    /// All views owned by or explicitly shared with this human. Return
    /// complete recipient lists internally so the service can verify shares.
    fn saved_views(&self, owner: &str) -> Result<Vec<SavedView>>;
    fn dashboards(&self, owner: &str) -> Result<Vec<Dashboard>>;
}
pub trait TicketRepository {
    fn labels(&self, scope: Option<&[String]>) -> Result<Vec<String>>;
    fn target_versions(&self, scope: Option<&[String]>) -> Result<Vec<String>>;
    fn reviews(&self) -> Result<i64>;
    fn detail(&self, lookup: Lookup) -> Result<Detail>;
    fn search(
        &self,
        search: Search,
        query: Option<docketed_query::Query>,
        scope: Option<&[String]>,
    ) -> Result<Vec<Hit>>;
    fn aggregate(
        &self,
        aggregate: Aggregate,
        query: Option<docketed_query::Query>,
        scope: Option<&[String]>,
    ) -> Result<Vec<Bucket>>;
}

/// Persist the operation and any receipt in the same transaction. Never
/// return Committed until all ticket revisions and history are durable.
pub trait TransactionalWriter {
    /// Successful writes record the event in the mutation transaction. Reads
    /// and failed operations record it here before returning to the caller.
    fn record(
        &self,
        access: &Access,
        activity: &audit::Activity,
        outcome: &'static str,
    ) -> Result<()>;
    fn write(&self, operation: Operation, access: &Access) -> Result<Outcome>;
}
pub enum Outcome {
    Unchanged(Value),
    Committed { value: Value, reviews: i64 },
}
pub trait ArchiveStore {
    fn export(&self) -> Result<Archive>;
    fn restore(&self, archive: Archive) -> Result<i64>;
}
pub trait Provider:
    ProjectRepository
    + IdentityRepository
    + ViewRepository
    + TicketRepository
    + TransactionalWriter
    + ArchiveStore
    + Send
    + Sync
{
}
impl<T> Provider for T where
    T: ProjectRepository
        + IdentityRepository
        + ViewRepository
        + TicketRepository
        + TransactionalWriter
        + ArchiveStore
        + Send
        + Sync
{
}

#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub reviews: i64,
    pub caller: Caller,
    pub actor: Actor,
    pub project: Option<String>,
    pub tickets: Vec<Revision>,
    pub restored: bool,
    pub views_changed: bool,
    // Internal notification routing only. Never serialize recipient IDs into events.
    #[serde(skip)]
    pub view_audience: Vec<String>,
    pub identities_changed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Revision {
    pub id: String,
    pub revision: i64,
}

pub fn fault(error: &anyhow::Error) -> Value {
    let mut value = json!({"error": error.to_string()});
    if let Some(Conflict(revision)) = error.downcast_ref::<Conflict>() {
        value["current_revision"] = json!(revision);
    }
    if let Some(diagnostic) = error.downcast_ref::<docketed_query::Diagnostic>() {
        value["start"] = json!(diagnostic.start);
        value["end"] = json!(diagnostic.end);
    }
    value
}

pub struct Service {
    provider: Arc<dyn Provider>,
    // Serialize commits with publication, so a late event cannot undo a newer
    // review count. Observers must not issue writes synchronously.
    publish: Mutex<Box<dyn Fn(Change) + Send>>,
}

impl Service {
    pub fn new(provider: Box<dyn Provider>, publish: impl Fn(Change) + Send + 'static) -> Self {
        Self::shared(Arc::from(provider), publish)
    }
    pub fn shared(provider: Arc<dyn Provider>, publish: impl Fn(Change) + Send + 'static) -> Self {
        Self {
            provider,
            publish: Mutex::new(Box::new(publish)),
        }
    }
    pub fn reviews(&self) -> Result<i64> {
        self.provider.reviews()
    }
    pub fn run(&self, operation: Operation, caller: Caller) -> Result<Value> {
        self.run_as(operation, &caller.into())
    }

    pub fn visible_reviews(&self, access: &Access) -> Result<i64> {
        if access.projects.is_none() {
            return self.reviews();
        }
        let filter = Aggregate {
            search: serde_json::from_value(json!({"status":"In review"}))?,
            group_by: None,
        };
        self.provider
            .aggregate(filter, None, access.projects.as_deref())?
            .first()
            .map(|b| b.count)
            .context("Missing review count")
    }

    /// Only callers verified by a transport may supply an actor. No incoming
    /// operation can choose an author, owner, editor or reviewer.
    pub fn run_as(&self, operation: Operation, actor: &Actor) -> Result<Value> {
        self.run_with(operation, &Access::local(actor.clone()))
    }

    pub fn run_with(&self, operation: Operation, access: &Access) -> Result<Value> {
        let activity = audit::Activity::from_operation(&operation);
        let result = self.dispatch(operation, access);
        if access.request_id.is_some() && (!activity.mutation || result.is_err()) {
            self.provider.record(
                access,
                &activity,
                audit::Activity::cause(result.as_ref().err()),
            )?;
        }
        result
    }

    fn dispatch(&self, operation: Operation, access: &Access) -> Result<Value> {
        use Operation::*;
        let actor = &access.actor;
        let caller = actor.origin;
        access.authorize(&operation)?;
        let scope = access.projects.as_deref();
        let users = || self.provider.visible_users(access);
        let directory = || -> Result<Vec<Identity>> {
            if scope.is_some() {
                users()
            } else {
                Ok(Vec::new())
            }
        };
        if actor.id != Caller::DEFAULT_OWNER || actor.owner_id != Caller::DEFAULT_OWNER {
            let people = self.provider.identities()?;
            let person = people
                .iter()
                .find(|p| p.id == actor.id)
                .context("Unknown caller")?;
            actor.check(person)?;
            ensure!(
                person.active
                    && people
                        .iter()
                        .any(|p| p.id == actor.owner_id && p.active && p.owner_id.is_none()),
                "Caller or owner is inactive"
            );
        }
        match operation {
            ListUsers => Ok(json!(users()?)),
            ListSavedViews => {
                let visible = directory()?;
                let mut result = Vec::new();
                for mut view in self.provider.saved_views(&actor.owner_id)? {
                    if !access.view_visible(&view, &visible) {
                        continue;
                    }
                    let shared =
                        access.redact_recipients(&view.owner, &mut view.shared_with, &visible);
                    let mut value = json!(view);
                    value["shared"] = json!(shared);
                    result.push(value);
                }
                Ok(Value::Array(result))
            }
            ListDashboards => {
                let visible = directory()?;
                let mut result = Vec::new();
                for mut dashboard in self.provider.dashboards(&actor.owner_id)? {
                    if !access.dashboard_visible(&dashboard, &visible) {
                        continue;
                    }
                    let shared = access.redact_recipients(
                        &dashboard.owner,
                        &mut dashboard.shared_with,
                        &visible,
                    );
                    let mut value = json!(dashboard);
                    value["shared"] = json!(shared);
                    result.push(value);
                }
                Ok(Value::Array(result))
            }
            RunSavedView(input) => {
                let visible = directory()?;
                let view = self
                    .provider
                    .saved_views(&actor.owner_id)?
                    .into_iter()
                    .find(|v| v.id == input.id && access.view_visible(v, &visible))
                    .ok_or_else(|| anyhow::anyhow!("Saved view not found"))?;
                let mut search = view.search;
                search.offset = input.offset;
                search.limit = input.limit;
                self.run_with(SearchTickets(search), access)
            }
            ListProjects => Ok(json!(self
                .provider
                .projects()?
                .into_iter()
                .filter(|p| access.can_read(&p.prefix))
                .collect::<Vec<_>>())),
            ListLabels => Ok(json!(self.provider.labels(scope)?)),
            ListTargetVersions => Ok(json!(self.provider.target_versions(scope)?)),
            GetTicket(a) => {
                let mut detail = self.provider.detail(a)?;
                if scope.is_some() {
                    ensure!(access.can_read(&detail.ticket.project), Forbidden);
                    detail.links.retain(|link| access.ticket_visible(&link.id));
                    for note in &mut detail.notes {
                        if note.kind == "link"
                            && !note
                                .text
                                .split_whitespace()
                                .last()
                                .is_some_and(|id| access.ticket_visible(id))
                        {
                            note.text = "Updated a restricted link".to_owned();
                        }
                    }
                }
                Ok(json!(detail))
            }
            ValidateQuery(a) => Ok(
                match docketed_query::parse_for(&a.dql, &actor.owner_id, &users()?) {
                    Ok(_) => json!({"valid":true}),
                    Err(e) => json!({"valid":false,"error":e.message,"start":e.start,"end":e.end}),
                },
            ),
            AggregateTickets(a) => {
                let query = if let Some(dql) = &a.search.dql {
                    Some(docketed_query::parse_for(dql, &actor.owner_id, &users()?)?)
                } else {
                    None
                };
                Ok(json!(self.provider.aggregate(a, query, scope)?))
            }
            SearchTickets(s) => {
                let query = if let Some(dql) = &s.dql {
                    Some(docketed_query::parse_for(dql, &actor.owner_id, &users()?)?)
                } else {
                    None
                };
                Ok(json!(self.provider.search(s, query, scope)?))
            }
            mut mutation => {
                let identities_changed = matches!(mutation, SaveIdentity(_));
                let views_changed = matches!(
                    mutation,
                    SaveView(_) | DeleteView(_) | SaveDashboard(_) | DeleteDashboard(_)
                );
                let saving_view = matches!(mutation, SaveView(_) | SaveDashboard(_));
                if let SaveDashboard(input) = &mutation {
                    ensure!(
                        (1..=24).contains(&input.widgets.len()),
                        "Choose 1–24 widgets"
                    );
                    let directory = users()?;
                    for search in input
                        .widgets
                        .iter()
                        .filter_map(|widget| widget.search.as_ref())
                    {
                        if let Some(dql) = &search.dql {
                            docketed_query::parse_for(dql, &actor.owner_id, &directory)?;
                        }
                    }
                }
                if let SaveView(input) = &mut mutation {
                    // A view starts with a fresh page. Keep the expression as
                    // written, so relative dates resolve anew on each run.
                    input.search.limit = None;
                    input.search.offset = None;
                    if let Some(dql) = input.search.dql.as_deref() {
                        docketed_query::parse_for(dql, &actor.owner_id, &users()?)?;
                    }
                }
                let publish = self.publish.lock().unwrap_or_else(|e| e.into_inner());
                // Include previous recipients so that removing access also
                // clears a connected viewer’s dashboard or saved search.
                let mut view_audience = Vec::new();
                if views_changed {
                    view_audience.push(actor.owner_id.clone());
                    let (board, id) = match &mutation {
                        SaveView(v) => (false, v.id.as_ref()),
                        DeleteView(v) => (false, Some(&v.id)),
                        SaveDashboard(d) => (true, d.id.as_ref()),
                        DeleteDashboard(d) => (true, Some(&d.id)),
                        _ => unreachable!(),
                    };
                    if let Some(id) = id {
                        let prior = if board {
                            self.provider
                                .dashboards(&actor.owner_id)?
                                .into_iter()
                                .find(|d| &d.id == id && d.owner == actor.owner_id)
                                .map(|d| d.shared_with)
                        } else {
                            self.provider
                                .saved_views(&actor.owner_id)?
                                .into_iter()
                                .find(|v| &v.id == id && v.owner == actor.owner_id)
                                .map(|v| v.shared_with)
                        };
                        view_audience.extend(prior.unwrap_or_default());
                    }
                }
                match self.provider.write(mutation, access)? {
                    Outcome::Unchanged(value) => Ok(value),
                    Outcome::Committed { mut value, reviews } => {
                        if saving_view {
                            if let Some(ids) = value["shared_with"].as_array() {
                                view_audience.extend(
                                    ids.iter().filter_map(|id| id.as_str().map(str::to_owned)),
                                );
                            }
                            value["shared"] = json!(value["shared_with"]
                                .as_array()
                                .is_some_and(|ids| !ids.is_empty()));
                        }
                        let mut tickets = Vec::new();
                        if !views_changed && !identities_changed {
                            for (key, rev) in [("id", "revision"), ("target_id", "target_revision")]
                            {
                                if let (Some(id), Some(revision)) =
                                    (value[key].as_str(), value[rev].as_i64())
                                {
                                    tickets.push(Revision {
                                        id: id.into(),
                                        revision,
                                    });
                                }
                            }
                        }
                        publish(Change {
                            reviews,
                            caller,
                            actor: actor.clone(),
                            project: value["prefix"].as_str().map(String::from),
                            tickets,
                            restored: false,
                            views_changed,
                            view_audience,
                            identities_changed,
                        });
                        Ok(value)
                    }
                }
            }
        }
    }
    pub fn export(&self) -> Result<Archive> {
        self.provider.export()
    }
    pub fn restore(&self, archive: Archive) -> Result<()> {
        let publish = self.publish.lock().unwrap_or_else(|e| e.into_inner());
        let reviews = self.provider.restore(archive)?;
        publish(Change {
            reviews,
            caller: Caller::Human,
            actor: Caller::Human.into(),
            project: None,
            tickets: vec![],
            restored: true,
            views_changed: true,
            view_audience: vec![],
            identities_changed: true,
        });
        Ok(())
    }
}
