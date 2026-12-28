use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

macro_rules! record {
 ($name:ident {$($key:ident:$kind:ty),* $(,)?}) => {
 #[derive(Debug,Serialize,Deserialize,Clone,JsonSchema)]
 #[serde(deny_unknown_fields)]
 pub struct $name {$(pub $key:$kind),*}
 };
}

record!(Project {
    prefix: String,
    name: String
});
record!(Search {
    query: Option<String>,
    project: Option<String>,
    status: Option<String>,
    label: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>
});
record!(Lookup {
    id: String,
    before: Option<i64>
});
record!(Create {
    title: String,
    project: Option<String>,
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
    id: String,
    title: String,
    status: String,
    project: String,
    excerpt: String,
    priority: String,
    updated: String,
    revision: i64
});
record!(Ticket {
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
record!(Detail {
    ticket: Ticket,
    notes: Vec<Note>,
    next_before: Option<i64>
});
record!(Receipt {
    id: String,
    revision: i64,
    note: Option<Note>
});
record!(Archive {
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
    AddProject(Project),
    SearchTickets(Search),
    GetTicket(Lookup),
    CreateTicket(Create),
    UpdateTicket(Patch),
    AddNote(Append),
    Review(Review),
}
