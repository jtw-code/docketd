//! Parse and validate DQL before handing a provider a query plan.
//! Relative times are resolved at parse time. Reparse saved DQL on each run.
mod dates;
mod identity;
mod lexer;
mod parser;

use std::{fmt, time::SystemTime};

use chrono::{DateTime, Utc};
use docketed_core::model::Identity;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub filter: Option<Expr>,
    pub order_by: Vec<Order>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Not(Box<Expr>),
    Predicate(Predicate),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Predicate {
    pub field: Field,
    pub op: Op,
    /// Zero for emptiness checks, one for comparisons. Lists may be empty
    /// when an identity function resolves to no active agents.
    pub values: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Integer(i64),
    /// UTC with three fractional digits and a Z suffix.
    Timestamp(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    NotContains,
    In,
    NotIn,
    IsEmpty,
    IsNotEmpty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub field: Field,
    pub descending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Id,
    Project,
    Title,
    Description,
    Status,
    Priority,
    Label,
    TargetVersion,
    Created,
    Updated,
    Revision,
    Creator,
    Assignee,
    Contributor,
    Text,
    NoteKind,
    NoteAuthor,
    NoteText,
    NoteCreated,
    NoteUrl,
    Commit,
}

/// A half-open byte range in the input UTF-8 string. At EOF both offsets
/// equal the input length so a client can show an insertion point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub message: String,
    pub start: usize,
    pub end: usize,
}

impl Diagnostic {
    fn new(start: usize, end: usize, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            start,
            end,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at bytes {}..{}", self.message, self.start, self.end)
    }
}

impl std::error::Error for Diagnostic {}

pub fn parse(source: &str) -> Result<Query, Diagnostic> {
    parse_at(source, SystemTime::now().into())
}

pub fn parse_at(source: &str, now: DateTime<Utc>) -> Result<Query, Diagnostic> {
    parser::parse(lexer::lex(source)?, now, Default::default())
}

/// Resolve names and functions against a single directory snapshot.
/// The owner is the human on whose behalf the request is running.
pub fn parse_for(source: &str, owner_id: &str, people: &[Identity]) -> Result<Query, Diagnostic> {
    let now = SystemTime::now().into();
    let directory = identity::Directory {
        owner_id: Some(owner_id),
        people,
    };
    parser::parse(lexer::lex(source)?, now, directory)
}
