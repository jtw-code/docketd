//! Application operations and storage contracts shared by every transport.
use anyhow::{ensure, Context, Result};
use docketd_core::{model::*, Caller, Conflict};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Mutex;

pub trait ProjectRepository {
    fn projects(&self) -> Result<Vec<Project>>;
}
pub trait IdentityRepository {
    fn identities(&self) -> Result<Vec<Identity>>;
}
pub trait ViewRepository {
    fn saved_views(&self, owner: &str) -> Result<Vec<SavedView>>;
}
pub trait TicketRepository {
    fn labels(&self) -> Result<Vec<String>>;
    fn target_versions(&self) -> Result<Vec<String>>;
    fn reviews(&self) -> Result<i64>;
    fn detail(&self, lookup: Lookup) -> Result<Detail>;
    fn search(
        &self,
        search: Search,
        query: Option<docketd_query::Query>,
        scope: Option<&[String]>,
    ) -> Result<Vec<Hit>>;
    fn aggregate(
        &self,
        aggregate: Aggregate,
        query: Option<docketd_query::Query>,
        scope: Option<&[String]>,
    ) -> Result<Vec<Bucket>>;
}

/// Persist the operation and any receipt in the same transaction. Never
/// return Committed until all ticket revisions and history are durable.
pub trait TransactionalWriter {
    fn write(&self, operation: Operation, caller: &Actor) -> Result<Outcome>;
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
    if let Some(diagnostic) = error.downcast_ref::<docketd_query::Diagnostic>() {
        value["start"] = json!(diagnostic.start);
        value["end"] = json!(diagnostic.end);
    }
    value
}

pub struct Service {
    provider: Box<dyn Provider>,
    // Serialize commits with publication, so a late event cannot undo a newer
    // review count. Observers must not issue writes synchronously.
    publish: Mutex<Box<dyn Fn(Change) + Send>>,
}

impl Service {
    pub fn new(provider: Box<dyn Provider>, publish: impl Fn(Change) + Send + 'static) -> Self {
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

    /// Only callers verified by a transport may supply an actor. No incoming
    /// operation can choose an author, owner, editor or reviewer.
    pub fn run_as(&self, operation: Operation, actor: &Actor) -> Result<Value> {
        use Operation::*;
        let caller = actor.origin;
        operation.authorize(caller)?;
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
            ListUsers => Ok(json!(self.provider.identities()?)),
            ListSavedViews => Ok(json!(self.provider.saved_views(&actor.owner_id)?)),
            RunSavedView(input) => {
                let view = self
                    .provider
                    .saved_views(&actor.owner_id)?
                    .into_iter()
                    .find(|v| v.id == input.id)
                    .ok_or_else(|| anyhow::anyhow!("Saved view not found"))?;
                let mut search = view.search;
                search.offset = input.offset;
                search.limit = input.limit;
                self.run_as(SearchTickets(search), actor)
            }
            ListProjects => Ok(json!(self.provider.projects()?)),
            ListLabels => Ok(json!(self.provider.labels()?)),
            ListTargetVersions => Ok(json!(self.provider.target_versions()?)),
            GetTicket(a) => Ok(json!(self.provider.detail(a)?)),
            ValidateQuery(a) => Ok(
                match docketd_query::parse_for(
                    &a.dql,
                    &actor.owner_id,
                    &self.provider.identities()?,
                ) {
                    Ok(_) => json!({"valid":true}),
                    Err(e) => json!({"valid":false,"error":e.message,"start":e.start,"end":e.end}),
                },
            ),
            AggregateTickets(a) => {
                let query = if let Some(dql) = &a.search.dql {
                    Some(docketd_query::parse_for(
                        dql,
                        &actor.owner_id,
                        &self.provider.identities()?,
                    )?)
                } else {
                    None
                };
                Ok(json!(self.provider.aggregate(a, query, None)?))
            }
            SearchTickets(s) => {
                let query = if let Some(dql) = &s.dql {
                    Some(docketd_query::parse_for(
                        dql,
                        &actor.owner_id,
                        &self.provider.identities()?,
                    )?)
                } else {
                    None
                };
                Ok(json!(self.provider.search(s, query, None)?))
            }
            mut mutation => {
                let identities_changed = matches!(mutation, SaveIdentity(_));
                let views_changed = matches!(mutation, SaveView(_) | DeleteView(_));
                if let SaveView(input) = &mut mutation {
                    // A view starts with a fresh page. Keep the expression as
                    // written, so relative dates resolve anew on each run.
                    input.search.limit = None;
                    input.search.offset = None;
                    if let Some(dql) = input.search.dql.as_deref() {
                        docketd_query::parse_for(
                            dql,
                            &actor.owner_id,
                            &self.provider.identities()?,
                        )?;
                    }
                }
                let publish = self.publish.lock().unwrap_or_else(|e| e.into_inner());
                match self.provider.write(mutation, actor)? {
                    Outcome::Unchanged(value) => Ok(value),
                    Outcome::Committed { value, reviews } => {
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
            identities_changed: true,
        });
        Ok(())
    }
}
