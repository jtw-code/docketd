use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

macro_rules! record {
 ($name:ident {$($(#[$meta:meta])* $key:ident:$kind:ty),* $(,)?}) => {
 #[derive(Debug,Serialize,Deserialize,Clone,JsonSchema)]
 #[serde(deny_unknown_fields)]
 pub struct $name {$( $(#[$meta])* pub $key:$kind),*}
 };
}

record!(Project {
    prefix: String,
    name: String
});
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Relevance,
    Updated,
    Created,
    Priority,
    Status,
    Title,
    Id,
    Project,
    Revision,
    TargetVersion,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Asc,
    Desc,
}

record!(Search {
    target_version: Option<String>,
    query: Option<String>,
    project: Option<String>,
    status: Option<String>,
    label: Option<String>,
    priority: Option<String>,
    open_only: Option<bool>,
    note_kind: Option<String>,
    author: Option<String>,
    has_links: Option<bool>,
    has_commit: Option<bool>,
    updated_from: Option<String>,
    updated_to: Option<String>,
    match_any: Option<bool>,
    sort: Option<Sort>,
    direction: Option<Direction>,
    limit: Option<u32>,
    offset: Option<u32>
});
record!(Lookup {
    id: String,
    before: Option<i64>
});
record!(Create {
    #[serde(skip_serializing_if = "Option::is_none")]
    target_version: Option<String>,
    title: String,
    project: String,
    description: Option<String>,
    labels: Option<Vec<String>>,
    priority: Option<String>,
    status: Option<String>,
    request_id: Option<String>
});
record!(Commit {
    repository: String,
    hash: String,
    branch: Option<String>
});
record!(Patch {
    target_version: Option<String>,
    commit: Option<Commit>,
    id: String,
    expected_revision: i64,
    title: Option<String>,
    description: Option<String>,
    labels: Option<Vec<String>>,
    priority: Option<String>,
    status: Option<String>
});
record!(Append {
    id: String,
    text: String,
    kind: Option<String>,
    urls: Option<Vec<String>>,
    request_id: Option<String>
});
record!(Review {
 commit:Option<Commit>,
    id: String,
    expected_revision: i64,
    text: String
});
record!(Hit {
    target_version: Option<String>,
    id: String,
    title: String,
    status: String,
    project: String,
    excerpt: String,
    created: String,
    priority: String,
    updated: String,
    revision: i64
});
record!(Ticket {
    target_version: Option<String>,
    id: String,
    project: String,
    title: String,
    description: String,
    status: String,
    priority: String,
    labels: Vec<String>,
    created: String,
    updated: String,
    revision: i64
});
record!(Note {
    commit: Option<Commit>,
    seq: i64,
    ticket: String,
    author: String,
    kind: String,
    text: String,
    urls: Vec<String>,
    created: String
});
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    RelatedTo,
    Documents,
    DocumentedBy,
    Blocks,
    BlockedBy,
    DependsOn,
    RequiredBy,
}

record!(LinkChange {
    id: String,
    expected_revision: i64,
    relation: Relation,
    target_id: String
});
record!(TicketLink {
    id: String,
    relation: Relation,
    target_id: String
});
record!(LinkedTicket {
    relation: Relation,
    id: String,
    title: String,
    status: String
});
record!(Detail {
    links: Vec<LinkedTicket>,
    ticket: Ticket,
    closing_commit: Option<Commit>,
    notes: Vec<Note>,
    next_before: Option<i64>
});
record!(Receipt {
    id: String,
    revision: i64,
    note: Option<Note>
});
record!(Archive {
    #[serde(default)]
    links: Vec<TicketLink>,
    version: u32,
    projects: Vec<Project>,
    tickets: Vec<Ticket>,
    notes: Vec<Note>,
    requests: Vec<(String,String,String)>
});

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", content = "input", rename_all = "snake_case")]
pub enum Operation {
    ListProjects,
    ListLabels,
    ListTargetVersions,
    AddProject(Project),
    SearchTickets(Search),
    GetTicket(Lookup),
    CreateTicket(Create),
    UpdateTicket(Patch),
    AddNote(Append),
    LinkTickets(LinkChange),
    UnlinkTickets(LinkChange),
    Review(Review),
}
