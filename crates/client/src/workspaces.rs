use crate::{Client, Error, Result};
use docketed_core::model::{LinkChange, Lookup, Operation, Relation, Search};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{btree_map::Entry, BTreeMap};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketRef {
    pub workspace: String,
    pub id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectRef {
    pub workspace: String,
    pub prefix: String,
}

/// Lookups return a cloned, pinned handle so an in-flight request cannot
/// change destinations when the desktop switches its active workspace.
#[derive(Default)]
pub struct Workspaces(BTreeMap<String, Client>);

impl Workspaces {
    pub fn insert(&mut self, id: &str, client: Client) -> Result<()> {
        if id.is_empty() || id.trim() != id || id.chars().any(char::is_control) {
            return Err(Error::InvalidWorkspace);
        }
        match self.0.entry(id.to_owned()) {
            Entry::Occupied(_) => Err(Error::DuplicateWorkspace),
            Entry::Vacant(entry) => {
                entry.insert(client);
                Ok(())
            }
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<Client> {
        self.0.remove(id)
    }

    pub fn get(&self, id: &str) -> Result<Client> {
        self.0.get(id).cloned().ok_or(Error::UnknownWorkspace)
    }

    pub async fn run(&self, workspace: &str, operation: Operation) -> Result<Value> {
        self.get(workspace)?.run(operation).await
    }

    pub async fn ticket(&self, ticket: &TicketRef, before: Option<i64>) -> Result<Value> {
        self.run(
            &ticket.workspace,
            Operation::GetTicket(Lookup {
                id: ticket.id.clone(),
                before,
            }),
        )
        .await
    }

    pub async fn search(&self, project: &ProjectRef, mut search: Search) -> Result<Value> {
        if search
            .project
            .as_ref()
            .is_some_and(|p| p != &project.prefix)
        {
            return Err(Error::WorkspaceMismatch);
        }
        search.project = Some(project.prefix.clone());
        self.run(&project.workspace, Operation::SearchTickets(search))
            .await
    }

    pub async fn link(
        &self,
        from: &TicketRef,
        relation: Relation,
        to: &TicketRef,
        expected_revision: i64,
    ) -> Result<Value> {
        let change = Self::change(from, relation, to, expected_revision)?;
        self.run(&from.workspace, Operation::LinkTickets(change))
            .await
    }

    pub async fn unlink(
        &self,
        from: &TicketRef,
        relation: Relation,
        to: &TicketRef,
        expected_revision: i64,
    ) -> Result<Value> {
        let change = Self::change(from, relation, to, expected_revision)?;
        self.run(&from.workspace, Operation::UnlinkTickets(change))
            .await
    }

    fn change(
        from: &TicketRef,
        relation: Relation,
        to: &TicketRef,
        expected_revision: i64,
    ) -> Result<LinkChange> {
        if from.workspace != to.workspace {
            return Err(Error::WorkspaceMismatch);
        }
        Ok(LinkChange {
            id: from.id.clone(),
            target_id: to.id.clone(),
            relation,
            expected_revision,
        })
    }
}
