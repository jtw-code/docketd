//! Compile the validated DQL tree to a parenthesized filter. Only constants
//! selected by enum variants and generated parameter names enter SQL text.
use crate::search;
use anyhow::{bail, Result};
use docketed_core::model::{Direction, Sort};
use docketed_query::{Expr, Field, Op, Order, Predicate, Value};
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

pub(super) struct Bindings<'a> {
    params: Vec<(String, SqlValue)>,
    db: &'a rusqlite::Connection,
    ranking: search::ranking::Context,
}

fn is_note(field: Field) -> bool {
    matches!(
        field,
        Field::NoteKind | Field::NoteAuthor | Field::NoteText | Field::NoteCreated | Field::NoteUrl
    )
}

fn needs_note(expr: &Expr) -> bool {
    match expr {
        Expr::And(items) | Expr::Or(items) => items.iter().any(needs_note),
        Expr::Not(_) => false,
        Expr::Predicate(p) => {
            is_note(p.field) && !matches!(p.op, Op::Ne | Op::NotIn | Op::NotContains | Op::IsEmpty)
        }
    }
}

impl<'a> Bindings<'a> {
    pub(super) fn new(db: &'a rusqlite::Connection, ranking: search::ranking::Context) -> Self {
        Self {
            params: Vec::new(),
            db,
            ranking,
        }
    }

    fn bind(&mut self, value: impl Into<SqlValue>) -> String {
        let name = format!(":dql{}", self.params.len());
        self.params.push((name.clone(), value.into()));
        name
    }

    pub(super) fn params(&self) -> Vec<(&str, &dyn ToSql)> {
        self.params
            .iter()
            .map(|(k, v)| (k.as_str(), v as &dyn ToSql))
            .collect()
    }

    pub(super) fn expression(&mut self, expr: &Expr) -> Result<String> {
        let test = self.boolean(expr)?;
        // Share one note among positive predicates, even across nested groups.
        // A ticket without notes can still match the other arm of an OR.
        if needs_note(expr) {
            Ok(format!(
                "EXISTS(SELECT 1 FROM (SELECT 1) LEFT JOIN notes n ON n.ticket=t.id WHERE {test})"
            ))
        } else {
            Ok(test)
        }
    }

    fn boolean(&mut self, expr: &Expr) -> Result<String> {
        match expr {
            Expr::And(items) | Expr::Or(items) => {
                let op = if matches!(expr, Expr::And(_)) {
                    " AND "
                } else {
                    " OR "
                };
                let parts = items
                    .iter()
                    .map(|e| self.boolean(e))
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
                if p.field == Text {
                    let hits =
                        search::ranking::matches(self.db, q, false, false, &mut self.ranking)?;
                    let hits = self.bind(hits);
                    format!("t.rowid IN (SELECT value->>0 FROM json_each({hits}))")
                } else {
                    self.full_text(p.field, q)
                }
            }
            (NoteAuthor, Op::Eq | Op::In) => {
                // A list may mix legacy transport roles and resolved principal IDs.
                let role = self.comparison("n.author", p, op)?;
                let actor = self.comparison("json_extract(n.actor,'$.id')", p, op)?;
                format!("({role} OR {actor})")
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
                    Creator => "json_extract(t.created_by,'$.id')",
                    Assignee => "t.assignee_id",
                    Contributor => "c.actor_id",
                    Created => "strftime('%Y-%m-%dT%H:%M:%fZ',t.created)",
                    Updated => "strftime('%Y-%m-%dT%H:%M:%fZ',t.updated)",
                    Label | NoteUrl => "item.value COLLATE NOCASE",
                    NoteKind => "n.kind",
                    NoteAuthor => "n.author",
                    // Equality and IN must use the same projection as FTS.
                    NoteText => "CASE WHEN n.kind <> 'link' THEN n.body END COLLATE NOCASE",
                    NoteCreated => "strftime('%Y-%m-%dT%H:%M:%fZ',n.created)",
                    Text | Commit => bail!("Invalid DQL comparison"),
                };
                let cmp = self.comparison(column, p, op)?;
                match field {
                    Label => format!("EXISTS(SELECT 1 FROM json_each(t.labels) item WHERE {cmp})"),
                    NoteUrl => format!("EXISTS(SELECT 1 FROM json_each(n.urls) item WHERE {cmp})"),
                    Contributor => format!(
                        "EXISTS(SELECT 1 FROM contributors c WHERE c.ticket=t.id AND {cmp})"
                    ),
                    // Negation includes tickets with missing values.
                    TargetVersion | Creator | Assignee => format!("coalesce({cmp}, 0)"),
                    _ => cmp,
                }
            }
        };
        Ok(if negate && is_note(p.field) {
            format!("NOT EXISTS(SELECT 1 FROM notes n WHERE n.ticket=t.id AND {test})")
        } else if negate {
            format!("NOT ({test})")
        } else {
            test
        })
    }

    fn comparison(&mut self, column: &str, p: &Predicate, op: Op) -> Result<String> {
        if op == Op::IsNotEmpty {
            return Ok(format!("nullif({column}, '') IS NOT NULL"));
        }
        // Expanded identity groups can contain thousands of IDs. Bind them
        // together to keep prepared statements small and reusable.
        if op == Op::In && p.values.len() > 50 {
            let ids = p
                .values
                .iter()
                .map(|value| match value {
                    Value::Text(id) => Ok(id),
                    _ => bail!("Expected identity IDs"),
                })
                .collect::<Result<Vec<_>>>()?;
            let names = self.bind(serde_json::to_string(&ids)?);
            return Ok(format!(
                "{column} IN (SELECT value FROM json_each({names}))"
            ));
        }
        let mut params = Vec::new();
        for value in &p.values {
            params.push(match value {
                Value::Integer(n) => self.bind(*n),
                Value::Text(s) | Value::Timestamp(s) => self.bind(s.clone()),
            });
        }
        if op == Op::In {
            if params.is_empty() {
                return Ok("0".into());
            }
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
            _ => terms,
        };
        let (words_table, fragments_table, rowid) = if field == Field::NoteText {
            ("note_words", "note_fragments", "n.seq")
        } else {
            ("ft", "fragments", "t.rowid")
        };
        let (words, parts, required) = search::search_terms(q, false);
        let words = self.bind(scope(words));
        let mut ids = format!("SELECT rowid FROM {words_table} WHERE {words_table} MATCH {words}");
        if parts != "\"\"" {
            let parts = self.bind(scope(parts));
            ids.push_str(&format!(
                " UNION ALL SELECT rowid FROM {fragments_table} WHERE {fragments_table} MATCH {parts}"
            ));
            if let Some(required) = required {
                let required = self.bind(scope(required));
                ids.push_str(&format!(
                    " AND rowid IN (SELECT rowid FROM {words_table} WHERE {words_table} MATCH {required})"
                ));
            }
        }
        format!("{rowid} IN ({ids})")
    }
}
