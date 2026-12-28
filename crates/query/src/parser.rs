use crate::identity::Directory;
use crate::lexer::{Kind, Token};
use crate::{dates, Diagnostic, Expr, Field, Op, Order, Predicate, Query, Value};
use chrono::{DateTime, Utc};
use std::collections::HashSet;

const MAX_NESTING: usize = 12;
const MAX_PREDICATES: usize = 32;
const MAX_LIST: usize = 50;
const MAX_SORT: usize = 5;
const MAX_SEARCH_BYTES: usize = 512;
const MAX_IDENTITIES: usize = 4096;

type Result<T> = std::result::Result<T, Diagnostic>;

pub(super) fn parse(
    tokens: Vec<Token>,
    now: DateTime<Utc>,
    directory: Directory<'_>,
) -> Result<Query> {
    let mut parser = Parser {
        tokens: &tokens,
        predicates: 0,
        now,
        directory,
        remaining_ids: MAX_IDENTITIES,
    };
    let filter = if parser.current().is("order") {
        None
    } else {
        Some(parser.or(0)?)
    };
    let order_by = if parser.consume("order") {
        parser.expect("by")?;
        parser.sort_keys()?
    } else {
        Vec::new()
    };
    if parser.current().kind != Kind::End {
        return Err(parser
            .current()
            .error("Unexpected token after query. Use AND, OR or ORDER BY"));
    }
    Ok(Query { filter, order_by })
}

struct Parser<'a> {
    // The lexer appends an end marker. It can be inspected but never consumed.
    tokens: &'a [Token],
    predicates: usize,
    now: DateTime<Utc>,
    directory: Directory<'a>,
    remaining_ids: usize,
}

impl<'a> Parser<'a> {
    fn current(&self) -> &'a Token {
        &self.tokens[0]
    }

    fn consume(&mut self, keyword: &str) -> bool {
        if self.current().is(keyword) {
            self.tokens = &self.tokens[1..];
            true
        } else {
            false
        }
    }

    fn expect(&mut self, keyword: &str) -> Result<()> {
        if !self.consume(keyword) {
            return Err(self
                .current()
                .error(format!("Expected {}", keyword.to_ascii_uppercase())));
        }
        Ok(())
    }

    fn or(&mut self, depth: usize) -> Result<Expr> {
        let first = self.and(depth)?;
        if !self.current().is("or") {
            return Ok(first);
        }
        let mut terms = vec![first];
        while self.consume("or") {
            terms.push(self.and(depth)?);
        }
        Ok(Expr::Or(terms))
    }

    fn and(&mut self, depth: usize) -> Result<Expr> {
        let first = self.unary(depth)?;
        if !self.current().is("and") {
            return Ok(first);
        }
        let mut terms = vec![first];
        while self.consume("and") {
            terms.push(self.unary(depth)?);
        }
        Ok(Expr::And(terms))
    }

    fn unary(&mut self, depth: usize) -> Result<Expr> {
        if depth > MAX_NESTING {
            return Err(self.current().error("More than 12 levels of nesting"));
        }
        if self.consume("not") {
            return Ok(Expr::Not(Box::new(self.unary(depth + 1)?)));
        }
        if self.consume("(") {
            let expr = self.or(depth + 1)?;
            self.expect(")")?;
            return Ok(expr);
        }
        self.predicate()
    }

    fn predicate(&mut self) -> Result<Expr> {
        self.predicates += 1;
        if self.predicates > MAX_PREDICATES {
            return Err(self.current().error("More than 32 predicates"));
        }
        let name = self.current();
        let field = self.field()?;
        let operator = self.current();
        let mut op = self.operator()?;
        if !field.allows(op) {
            return Err(operator.error(format!("Operator not supported for {}", name.text)));
        }
        let mut values = Vec::new();
        if !matches!(op, Op::IsEmpty | Op::IsNotEmpty) {
            let list = matches!(op, Op::In | Op::NotIn);
            if list {
                self.expect("(")?;
            }
            let mut seen = HashSet::new();
            let mut count = 0;
            loop {
                if count == MAX_LIST {
                    return Err(self.current().error("More than 50 values in list"));
                }
                count += 1;
                if matches!(
                    field,
                    Field::Creator | Field::Assignee | Field::Contributor | Field::NoteAuthor
                ) {
                    let group = self.identity_value(field, &mut seen, &mut values)?;
                    if group && !list {
                        op = if op == Op::Eq { Op::In } else { Op::NotIn };
                    }
                } else {
                    values.push(self.value(field, op)?);
                }
                if !list || !self.consume(",") {
                    break;
                }
            }
            if list {
                self.expect(")")?;
            }
        }
        Ok(Expr::Predicate(Predicate { field, op, values }))
    }

    fn field(&mut self) -> Result<Field> {
        let token = self.current();
        if token.kind != Kind::Word {
            return Err(token.error("Expected a field name"));
        }
        self.tokens = &self.tokens[1..];
        let field = match token.text.to_ascii_lowercase().as_str() {
            "id" => Field::Id,
            "project" => Field::Project,
            "title" => Field::Title,
            "description" => Field::Description,
            "status" => Field::Status,
            "priority" => Field::Priority,
            "label" | "labels" => Field::Label,
            "target_version" => Field::TargetVersion,
            "created" => Field::Created,
            "updated" => Field::Updated,
            "revision" => Field::Revision,
            "creator" => Field::Creator,
            "assignee" => Field::Assignee,
            "contributor" => Field::Contributor,
            "text" => Field::Text,
            "note.kind" => Field::NoteKind,
            "note.author" => Field::NoteAuthor,
            "note.text" => Field::NoteText,
            "note.created" => Field::NoteCreated,
            "note.url" => Field::NoteUrl,
            "commit" => Field::Commit,
            _ => return Err(token.error("Unknown field")),
        };
        Ok(field)
    }

    fn operator(&mut self) -> Result<Op> {
        if self.consume("is") {
            let negative = self.consume("not");
            self.expect("empty")?;
            return Ok(if negative {
                Op::IsNotEmpty
            } else {
                Op::IsEmpty
            });
        }
        if self.consume("not") {
            self.expect("in")?;
            return Ok(Op::NotIn);
        }
        if self.consume("in") {
            return Ok(Op::In);
        }
        let token = self.current();
        let op = match (token.kind, token.text.as_str()) {
            (Kind::Symbol, "=") => Op::Eq,
            (Kind::Symbol, "!=") => Op::Ne,
            (Kind::Symbol, ">") => Op::Gt,
            (Kind::Symbol, ">=") => Op::Ge,
            (Kind::Symbol, "<") => Op::Lt,
            (Kind::Symbol, "<=") => Op::Le,
            (Kind::Symbol, "~") => Op::Contains,
            (Kind::Symbol, "!~") => Op::NotContains,
            _ => return Err(token.error("Expected a comparison, IN or IS EMPTY")),
        };
        self.tokens = &self.tokens[1..];
        Ok(op)
    }

    fn literal_token(&mut self) -> Result<&'a Token> {
        let token = self.current();
        if !matches!(token.kind, Kind::Word | Kind::Quoted) || token.text.trim().is_empty() {
            return Err(
                token.error("Expected a non-empty value. Use IS EMPTY to test for missing values")
            );
        }
        self.tokens = &self.tokens[1..];
        Ok(token)
    }

    /// A group operand turns equality into set membership, including when
    /// the group happens to contain zero or one agent.
    fn identity_value(
        &mut self,
        field: Field,
        seen: &mut HashSet<&'a str>,
        values: &mut Vec<Value>,
    ) -> Result<bool> {
        let token = self.literal_token()?;
        let function = token.kind == Kind::Word && self.consume("(");
        let directory = self.directory;
        let mut group = false;
        let mut ids = Vec::new();
        if function {
            if token.is("currentUser") {
                self.expect(")")?;
                ids.push(directory.current(token)?.id.as_str());
            } else {
                let owner = if token.is("myAgents") {
                    self.expect(")")?;
                    directory.current(token)?
                } else if token.is("agentsOf") {
                    let arg = self.literal_token()?;
                    self.expect(")")?;
                    let person = directory.lookup(arg)?;
                    if person.owner_id.is_some() {
                        return Err(arg.error("agentsOf requires a human owner"));
                    }
                    person
                } else {
                    return Err(token.error("Expected currentUser(), myAgents() or agentsOf(name)"));
                };
                group = true;
                ids.extend(directory.agents(owner).take(self.remaining_ids + 1));
            }
        } else if field == Field::NoteAuthor && token.text.eq_ignore_ascii_case("human") {
            ids.push("human");
        } else if field == Field::NoteAuthor && token.text.eq_ignore_ascii_case("agent") {
            ids.push("agent");
        } else {
            ids.push(directory.lookup(token)?.id.as_str());
        }
        self.remaining_ids = self
            .remaining_ids
            .checked_sub(ids.len())
            .ok_or_else(|| token.error("More than 4096 expanded identity values"))?;
        for id in ids {
            if seen.insert(id) {
                values.push(Value::Text(id.to_owned()));
            }
        }
        Ok(group)
    }

    fn value(&mut self, field: Field, op: Op) -> Result<Value> {
        let token = self.literal_token()?;
        let text = token.text.as_str();
        if matches!(op, Op::Contains | Op::NotContains) && text.len() > MAX_SEARCH_BYTES {
            return Err(token.error("Search value exceeds 512 UTF-8 bytes"));
        }
        let is_function = token.kind == Kind::Word && self.consume("(");
        if matches!(field, Field::Created | Field::Updated | Field::NoteCreated) {
            let dt = if is_function {
                self.expect(")")?;
                dates::function(text, self.now)
                    .ok_or_else(|| token.error("Expected now(), startOfWeek() or startOfMonth()"))?
            } else {
                dates::literal(text, self.now).ok_or_else(|| {
                    token.error(
                        "Expected YYYY-MM-DD, an RFC 3339 timestamp or a relative date like -7d",
                    )
                })?
            };
            let stamp = dates::timestamp(dt)
                .ok_or_else(|| token.error("Date must fall within years 0001–9999 UTC"))?;
            return Ok(Value::Timestamp(stamp));
        }
        if is_function {
            return Err(token.error("Functions require a date or identity field"));
        }
        let choice = |allowed: &[&str]| {
            allowed
                .iter()
                .find(|v| text.eq_ignore_ascii_case(v))
                .map(|v| v.to_string())
                .ok_or_else(|| token.error(format!("Expected one of {}", allowed.join(", "))))
        };
        let canonical = match field {
            Field::Status => choice(&["Backlog", "In progress", "Blocked", "In review", "Done"])?,
            Field::Priority => choice(&["Low", "Normal", "High", "Urgent"])?,
            Field::NoteKind => {
                choice(&["work", "research", "review", "status", "link", "assignment"])?
            }
            Field::Revision => {
                let n = text
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n >= 0)
                    .ok_or_else(|| token.error("Expected a nonnegative integer"))?;
                return Ok(Value::Integer(n));
            }
            Field::TargetVersion => {
                let version = text.strip_prefix('v').unwrap_or(text);
                if version.len() > 64 || semver::Version::parse(version).is_err() {
                    return Err(token.error("Expected a semantic version like 1.2.0 or 1.2.0-rc.1"));
                }
                version.to_string()
            }
            Field::Project => {
                if !valid_project(text) {
                    return Err(token.error("Expected a project prefix of 1–12 letters"));
                }
                text.to_ascii_uppercase()
            }
            Field::Id if !matches!(op, Op::Contains | Op::NotContains) => {
                if !text.split_once('-').is_some_and(|(prefix, seq)| {
                    valid_project(prefix)
                        && seq.bytes().all(|b| b.is_ascii_digit())
                        && !seq.starts_with('0')
                        && seq.parse::<i64>().is_ok()
                }) {
                    return Err(token.error("Expected a ticket ID like APP-42"));
                }
                text.to_ascii_uppercase()
            }
            _ => text.to_string(),
        };
        Ok(Value::Text(canonical))
    }

    fn sort_keys(&mut self) -> Result<Vec<Order>> {
        use Field::*;
        let mut order: Vec<Order> = Vec::new();
        loop {
            let token = self.current();
            let field = self.field()?;
            if !matches!(
                field,
                Id | Project
                    | Title
                    | Status
                    | Priority
                    | Created
                    | Updated
                    | Revision
                    | TargetVersion
            ) {
                return Err(token.error("Cannot sort by this field"));
            }
            if order.len() == MAX_SORT {
                return Err(token.error("More than five sort keys"));
            }
            if order.iter().any(|key| key.field == field) {
                return Err(token.error("Duplicate sort key"));
            }
            let descending = self.consume("desc");
            if !descending {
                self.consume("asc");
            }
            order.push(Order { field, descending });
            if !self.consume(",") {
                return Ok(order);
            }
        }
    }
}

fn valid_project(prefix: &str) -> bool {
    (1..=12).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_alphabetic())
}

impl Field {
    fn allows(self, op: Op) -> bool {
        use Field::*;
        match op {
            Op::IsEmpty | Op::IsNotEmpty => self != Text,
            Op::Contains | Op::NotContains => matches!(
                self,
                Id | Title | Description | Label | Text | NoteText | NoteUrl
            ),
            Op::Lt | Op::Le | Op::Ge | Op::Gt => matches!(
                self,
                Created | Updated | NoteCreated | Revision | Priority | TargetVersion
            ),
            Op::Eq | Op::Ne | Op::In | Op::NotIn => !matches!(self, Commit | Text),
        }
    }
}
