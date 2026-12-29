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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    Project,
    Status,
    Priority,
    Creator,
    Assignee,
    Day,
    Week,
    Month,
}
record!(Aggregate { search:Search,group_by:Option<GroupBy> });
record!(Bucket { key:Option<String>,count:i64 });
record!(ValidateQuery { dql: String });
record!(Search {
    assignee_id:Option<String>,
    creator_id:Option<String>,
    contributor_id:Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dql: Option<String>,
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
    #[serde(skip_serializing_if="Option::is_none")]
    pull_request_url: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    target_branch: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    assignee_id:Option<String>,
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
record!(Assign {
    id: String,
    assignee_id: String,
    expected_revision: i64
});
record!(Unassign {
    id: String,
    expected_revision: i64
});
record!(Patch {
    #[serde(skip_serializing_if="Option::is_none")]
    pull_request_url: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    target_branch: Option<String>,
    assignee_id:Option<String>,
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
    assignee_id: Option<String>,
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
record!(Actor {
    id: String,
    owner_id: String,
    origin: super::Caller
});
record!(Activity {
    ticket: String,
    revision: i64,
    created: String,
    actor: Actor,
    action: String
});
record!(Ticket {
    #[serde(skip_serializing_if="Option::is_none")]
    pull_request_url: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    target_branch: Option<String>,
    created_by:Option<Actor>,
    updated_by:Option<Actor>,
    reviewed_by:Option<Actor>,
    closed_by:Option<Actor>,
    assignee_id:Option<String>,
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
    #[serde(skip_serializing_if="Option::is_none")]
    actor: Option<Actor>,
    #[serde(skip_serializing_if="Option::is_none")]
    previous_assignee_id:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    assignee_id:Option<String>,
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
record!(Identity {
    id:String,
    name:String,
    owner_id:Option<String>,
    instance:Option<String>,
    active:bool,
    revision:i64
});
record!(SaveIdentity {
    id:Option<String>,
    expected_revision:Option<i64>,
    name:String,
    owner_id:Option<String>,
    instance:Option<String>,
    active:bool
});
record!(SavedView {
    id: String,
    owner: String,
    #[serde(default)]
    shared_with: Vec<String>,
    name: String,
    pinned: bool,
    search: Search,
    revision: i64
});
record!(SaveView {
    id: Option<String>,
    expected_revision: Option<i64>,
    /// Explicit recipient human IDs. Omit to preserve existing shares, or send [] for private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_with: Option<Vec<String>>,
    name: String,
    pinned: bool,
    search: Search
});
record!(DeleteView {
    id: String,
    expected_revision: i64
});
record!(RunSavedView {
    id: String,
    limit: Option<u32>,
    offset: Option<u32>
});
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Count,
    Table,
    Bar,
    Pie,
}
record!(Widget {
    title: String,
    kind: WidgetKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_by: Option<GroupBy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    view_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search: Option<Search>
});
record!(Dashboard {
    id: String,
    owner: String,
    name: String,
    #[serde(default)]
    shared_with: Vec<String>,
    revision: i64,
    columns: u8,
    widgets: Vec<Widget>
});
record!(SaveDashboard {
    id: Option<String>,
    expected_revision: Option<i64>,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_with: Option<Vec<String>>,
    columns: u8,
    widgets: Vec<Widget>
});
record!(DeleteDashboard {
    id: String,
    expected_revision: i64
});
record!(Archive {
    #[serde(default)]
    dashboards: Vec<Dashboard>,
    #[serde(default)]
    activity:Vec<Activity>,
    #[serde(default)]
    identities:Vec<Identity>,
    #[serde(default)]
    saved_views: Vec<SavedView>,
    #[serde(default)]
    project_counters: std::collections::BTreeMap<String,i64>,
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
    ListUsers,
    SaveIdentity(SaveIdentity),
    ListSavedViews,
    RunSavedView(RunSavedView),
    SaveView(SaveView),
    DeleteView(DeleteView),
    ListDashboards,
    SaveDashboard(SaveDashboard),
    DeleteDashboard(DeleteDashboard),
    ListLabels,
    ListTargetVersions,
    AddProject(Project),
    SearchTickets(Search),
    AggregateTickets(Aggregate),
    ValidateQuery(ValidateQuery),
    GetTicket(Lookup),
    CreateTicket(Create),
    UpdateTicket(Patch),
    AssignTicket(Assign),
    UnassignTicket(Unassign),
    AddNote(Append),
    LinkTickets(LinkChange),
    UnlinkTickets(LinkChange),
    Review(Review),
}

impl Relation {
    pub fn inverse(self) -> Self {
        use Relation::*;
        match self {
            RelatedTo => RelatedTo,
            Documents => DocumentedBy,
            DocumentedBy => Documents,
            Blocks => BlockedBy,
            BlockedBy => Blocks,
            DependsOn => RequiredBy,
            RequiredBy => DependsOn,
        }
    }

    pub fn name(self) -> &'static str {
        use Relation::*;
        match self {
            RelatedTo => "related_to",
            Documents => "documents",
            DocumentedBy => "documented_by",
            Blocks => "blocks",
            BlockedBy => "blocked_by",
            DependsOn => "depends_on",
            RequiredBy => "required_by",
        }
    }

    // Each relationship has just one stored direction. Sort the endpoints
    // of a symmetric link so selecting either end produces the same key.
    pub fn key<'a>(self, id: &'a str, other: &'a str) -> (&'a str, &'static str, &'a str) {
        use Relation::*;
        match self {
            RelatedTo if id > other => (other, self.name(), id),
            DocumentedBy | BlockedBy | RequiredBy => (other, self.inverse().name(), id),
            _ => (id, self.name(), other),
        }
    }
}
