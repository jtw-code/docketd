//! Compile the validated DQL tree to a parenthesized filter. Only constants
//! selected by enum variants and generated parameter names enter SQL text.
use crate::search;
use anyhow::{bail, ensure, Result};
use docketd_core::model::{Direction, Sort};
use docketd_query::{Expr, Field, Op, Order, Predicate, Value};
use rusqlite::{types::Value as SqlValue, ToSql};

pub(super) fn priority_rank(column: &str) -> String {
    format!("CASE {column} WHEN 'Low' THEN 1 WHEN 'Normal' THEN 2 WHEN 'High' THEN 3 ELSE 4 END")
}

pub(super) fn ordering(keys: &[Order]) -> Result<String> {
    let mut terms = Vec::new();
    for key in keys {
        let sort = match key.field {
            Field::Project => Sort::Project,
            Field::Id => Sort::Id,
            Field::Priority => Sort::Priority,
            Field::Status => Sort::Status,
            Field::Title => Sort::Title,
            Field::TargetVersion => Sort::TargetVersion,
            Field::Created => Sort::Created,
            Field::Updated => Sort::Updated,
            Field::Revision => Sort::Revision,
            _ => bail!("Invalid DQL sort field"),
        };
        let direction = if key.descending {
            Direction::Desc
        } else {
            Direction::Asc
        };
        terms.push(search::ordering(Some(sort), Some(direction)));
    }
    Ok(terms.join(", "))
}

#[derive(Default)]
pub(super) struct Bindings(Vec<(String, SqlValue)>);

impl Bindings {
    fn bind(&mut self, value: impl Into<SqlValue>) -> String {
        let name = format!(":dql{}", self.0.len());
        self.0.push((name.clone(), value.into()));
        name
    }

    pub(super) fn params(&self) -> Vec<(&str, &dyn ToSql)> {
        self.0
            .iter()
            .map(|(k, v)| (k.as_str(), v as &dyn ToSql))
            .collect()
    }

    pub(super) fn expression(&mut self, expr: &Expr) -> Result<String> {
        match expr {
            Expr::And(items) | Expr::Or(items) => {
                let op = if matches!(expr, Expr::And(_)) {
                    " AND "
                } else {
                    " OR "
                };
                let parts = items
                    .iter()
                    .map(|e| self.expression(e))
                    .collect::<Result<Vec<_>>>()?;
                Ok(format!("({})", parts.join(op)))
            }
            Expr::Not(inner) => Ok(format!("NOT ({})", self.expression(inner)?)),
            Expr::Predicate(p) => self.predicate(p),
        }
    }

    fn predicate(&mut self, p: &Predicate) -> Result<String> {
        use Field::*;
        // Negate the whole existence check. A ticket with labels [a,b]
        // must not match "label != a" merely because it has label b.
        let (op, negate) = match p.op {
            Op::Ne => (Op::Eq, true),
            Op::NotIn => (Op::In, true),
            Op::NotContains => (Op::Contains, true),
            Op::IsEmpty => (Op::IsNotEmpty, true),
            other => (other, false),
        };
        let test = match (p.field, op) {
            // Match get_ticket's closing_commit. Reopening a ticket, or closing
            // it again without a commit, must hide the previous closure.
            (Commit, Op::IsNotEmpty) => "(t.status='Done' AND (SELECT n.commit_ref FROM notes n
                WHERE n.ticket=t.id AND n.kind='status' ORDER BY n.seq DESC LIMIT 1) IS NOT NULL)"
                .into(),
            (Text | Title | Description | NoteText, Op::Contains) => {
                let [Value::Text(q)] = p.values.as_slice() else {
                    bail!("Invalid search term")
                };
                self.full_text(p.field, q)
            }
            (field, _) => {
                let column = match field {
                    Id => "t.id",
                    Project => "t.project",
                    Priority => "t.priority",
                    Status => "t.status",
                    Revision => "t.revision",
                    Title => "t.title COLLATE NOCASE",
                    Description => "t.description COLLATE NOCASE",
                    TargetVersion => "t.target_version COLLATE release_version",
                    Created => "strftime('%Y-%m-%dT%H:%M:%fZ',t.created)",
                    Updated => "strftime('%Y-%m-%dT%H:%M:%fZ',t.updated)",
                    Label | NoteUrl => "item.value COLLATE NOCASE",
                    NoteKind => "n.kind",
                    NoteAuthor => "n.author",
                    NoteText => "n.body COLLATE NOCASE",
                    NoteCreated => "strftime('%Y-%m-%dT%H:%M:%fZ',n.created)",
                    Text | Commit => bail!("Invalid DQL comparison"),
                };
                let cmp = self.comparison(column, p, op)?;
                match field {
                    Label => format!("EXISTS(SELECT 1 FROM json_each(t.labels) item WHERE {cmp})"),
                    NoteUrl => format!("EXISTS(SELECT 1 FROM notes n, json_each(n.urls) item WHERE n.ticket=t.id AND {cmp})"),
                    NoteKind | NoteAuthor | NoteText | NoteCreated =>
                        format!("EXISTS(SELECT 1 FROM notes n WHERE n.ticket=t.id AND {cmp})"),
                    // Ensure Boolean negation includes tickets with no version.
                    TargetVersion => format!("coalesce({cmp}, 0)"),
                    _ => cmp,
                }
            }
        };
        Ok(if negate {
            format!("NOT ({test})")
        } else {
            test
        })
    }

    fn comparison(&mut self, column: &str, p: &Predicate, op: Op) -> Result<String> {
        if op == Op::IsNotEmpty {
            return Ok(format!("nullif({column}, '') IS NOT NULL"));
        }
        let mut params = Vec::new();
        for value in &p.values {
            params.push(match value {
                Value::Integer(n) => self.bind(*n),
                Value::Text(s) | Value::Timestamp(s) => self.bind(s.clone()),
            });
        }
        if op == Op::In {
            ensure!(!params.is_empty(), "Empty IN list");
            return Ok(format!("{column} IN ({})", params.join(",")));
        }
        let [value] = params.as_slice() else {
            bail!("Expected one comparison value")
        };
        let operator = match op {
            Op::Eq => return Ok(format!("{column} = {value}")),
            Op::Contains => return Ok(format!("instr(lower({column}), lower({value})) > 0")),
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            _ => bail!("Unsupported DQL operator"),
        };
        if p.field == Field::Priority {
            Ok(format!(
                "{} {operator} {}",
                priority_rank(column),
                priority_rank(value)
            ))
        } else {
            Ok(format!("{column} {operator} {value}"))
        }
    }

    // Bind FTS expressions separately from SQL. Never expose the SQLite MATCH
    // language. Reuse the same word, phrase and trigram rules as basic search.
    fn full_text(&mut self, field: Field, q: &str) -> String {
        let scope = |terms: String| match field {
            Field::Title => format!("title : ({terms})"),
            Field::Description => format!("description : ({terms})"),
            Field::NoteText => format!("notes : ({terms})"),
            _ => terms,
        };
        let (words, parts, required) = search::search_terms(q, false);
        let words = self.bind(scope(words));
        let mut ids = format!("SELECT rowid FROM ft WHERE ft MATCH {words}");
        if parts != "\"\"" {
            let parts = self.bind(scope(parts));
            ids.push_str(&format!(
                " UNION ALL SELECT rowid FROM fragments WHERE fragments MATCH {parts}"
            ));
            if let Some(required) = required {
                let required = self.bind(scope(required));
                ids.push_str(&format!(
                    " AND rowid IN (SELECT rowid FROM ft WHERE ft MATCH {required})"
                ));
            }
        }
        format!("t.rowid IN ({ids})")
    }
}
