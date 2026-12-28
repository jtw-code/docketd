use crate::model::*;
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::{path::Path, sync::Mutex};

#[derive(Debug)]
pub struct Conflict(pub i64);
impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Revision conflict. Current revision is {}", self.0)
    }
}
impl std::error::Error for Conflict {}

pub struct Store {
    db: Mutex<Connection>,
    changed: Box<dyn Fn(i64) + Send + Sync>,
}
fn count(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT count(*) FROM tickets WHERE status='In review'",
        [],
        |r| r.get(0),
    )?)
}
fn now(db: &Connection) -> Result<String> {
    Ok(
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?,
    )
}
fn required(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.contains('\0')
}
fn project(p: &Project) -> Result<()> {
    ensure!(
        required(&p.name, 100)
            && required(&p.prefix, 12)
            && p.prefix.bytes().all(|c| c.is_ascii_uppercase()),
        "Use a project name and 1–12 uppercase letters for the prefix"
    );
    Ok(())
}
fn status(s: &str) -> Result<()> {
    ensure!(
        matches!(
            s,
            "Backlog" | "In progress" | "Blocked" | "In review" | "Done"
        ),
        "Unknown status"
    );
    Ok(())
}
fn validate(t: &Ticket) -> Result<()> {
    ensure!(
        required(&t.title, 300) && t.description.len() <= 100000,
        "Title required (300 bytes max), description up to 100 KB"
    );
    ensure!(
        t.revision > 0 && t.labels.len() <= 32 && t.labels.iter().all(|l| required(l, 60)),
        "Invalid revision or labels"
    );
    ensure!(
        matches!(t.priority.as_str(), "Low" | "Normal" | "High" | "Urgent"),
        "Unknown priority"
    );
    status(&t.status)
}
pub fn evidence(s: &str) -> Result<()> {
    let url = url::Url::parse(s)?;
    ensure!(
        matches!(url.scheme(), "https" | "http") && url.host().is_some() && s.len() <= 4096,
        "Expected an HTTP(S) evidence URL"
    );
    Ok(())
}
fn array(row: &Row, i: usize) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(&row.get::<_, String>(i)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })
}
fn ticket(r: &Row) -> rusqlite::Result<Ticket> {
    Ok(Ticket {
        id: r.get(0)?,
        project: r.get(1)?,
        title: r.get(2)?,
        description: r.get(3)?,
        status: r.get(4)?,
        priority: r.get(5)?,
        labels: array(r, 6)?,
        created: r.get(7)?,
        updated: r.get(8)?,
        revision: r.get(9)?,
    })
}
fn note(r: &Row) -> rusqlite::Result<Note> {
    Ok(Note {
        commit: r
            .get::<_, Option<String>>(7)?
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    7,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?,
        seq: r.get(0)?,
        ticket: r.get(1)?,
        author: r.get(2)?,
        kind: r.get(3)?,
        text: r.get(4)?,
        urls: array(r, 5)?,
        created: r.get(6)?,
    })
}
fn load(db: &Connection, id: &str) -> Result<Ticket> {
    db.query_row(
        "SELECT * FROM tickets WHERE id=?",
        [id.to_ascii_uppercase()],
        ticket,
    )
    .context("Ticket not found")
}
fn all<T>(db: &Connection, sql: &str, read: fn(&Row) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map([], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn projects(db: &Connection) -> Result<Vec<Project>> {
    all(
        db,
        "SELECT prefix,name FROM projects ORDER BY prefix",
        |r| {
            Ok(Project {
                prefix: r.get(0)?,
                name: r.get(1)?,
            })
        },
    )
}
fn detail(db: &Connection, a: Lookup) -> Result<Detail> {
    let ticket = load(db, &a.id)?;
    let mut stmt = db.prepare(
        "SELECT * FROM notes WHERE ticket=?1 AND (?2 IS NULL OR seq<?2) ORDER BY seq DESC LIMIT 21",
    )?;
    let mut notes = stmt
        .query_map(params![ticket.id, a.before], note)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next_before = if notes.len() > 20 {
        notes.pop();
        notes.last().map(|n| n.seq)
    } else {
        None
    };
    Ok(Detail {
        ticket,
        notes,
        next_before,
    })
}
// Quote every term so user input cannot introduce FTS operators.
fn search(db: &Connection, s: Search) -> Result<Vec<Hit>> {
    let q = s.query.as_deref().unwrap_or("").trim();
    ensure!(q.len() <= 512, "Query too long");
    if let Some(ref st) = s.status {
        status(st)?;
    }
    let exact = if q.is_empty()
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tickets WHERE id=?)",
            [q.to_ascii_uppercase()],
            |r| r.get::<_, bool>(0),
        )? {
        Some(q.to_ascii_uppercase())
    } else {
        None
    };
    let mut terms = vec![];
    for (i, part) in q.split('"').enumerate() {
        if i % 2 == 1 {
            if !part.trim().is_empty() {
                terms.push(format!("\"{part}\""));
            }
        } else {
            for word in part.split_whitespace() {
                let term = word.trim_end_matches('*');
                if !term.is_empty() {
                    terms.push(format!("\"{term}\"{}", if term != word { "*" } else { "" }));
                }
            }
        }
    }
    if terms.is_empty() {
        terms.push("\"\"".to_owned());
    }
    let mut stmt = db.prepare(include_str!("search.sql"))?;
    let rows = stmt.query_map(
        params![
            terms.join(" "),
            exact,
            s.project,
            s.status,
            s.label,
            s.limit.unwrap_or(30).clamp(1, 100),
            s.offset.unwrap_or(0)
        ],
        |r| {
            Ok(Hit {
                id: r.get(0)?,
                title: r.get(1)?,
                status: r.get(2)?,
                project: r.get(3)?,
                excerpt: r.get(4)?,
                priority: r.get(5)?,
                updated: r.get(6)?,
                revision: r.get(7)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn insert(db: &Connection, t: &Ticket) -> Result<()> {
    validate(t)?;
    db.execute(
        "INSERT INTO tickets VALUES(?,?,?,?,?,?,?,?,?,?)",
        params![
            t.id,
            t.project,
            t.title,
            t.description,
            t.status,
            t.priority,
            json!(t.labels).to_string(),
            t.created,
            t.updated,
            t.revision
        ],
    )?;
    Ok(())
}
fn append(db: &Connection, mut n: Note) -> Result<Note> {
    ensure!(
        required(&n.text, 50000) && n.urls.len() <= 12,
        "Note required (50 KB max), up to 12 links"
    );
    if let Some(c) = &n.commit {
        ensure!(
            n.kind == "status"
                && n.text.ends_with("→ Done")
                && required(&c.repository, 512)
                && (7..=64).contains(&c.hash.len())
                && c.hash.bytes().all(|v| v.is_ascii_hexdigit())
                && c.branch.as_ref().is_none_or(|b| required(b, 255)),
            "Provide repository, 7–64 hexadecimal commit hash and optional branch when closing"
        );
    }
    for u in &n.urls {
        evidence(u)?;
    }
    db.execute(
        "INSERT INTO notes VALUES(NULLIF(?,0),?,?,?,?,?,?,?)",
        params![
            n.seq,
            n.ticket,
            n.author,
            n.kind,
            n.text,
            json!(n.urls).to_string(),
            n.created,
            n.commit.as_ref().map(|v| json!(v).to_string())
        ],
    )?;
    n.seq = db.last_insert_rowid();
    Ok(n)
}
fn write(db: &Connection, op: Operation, author: &str) -> Result<Value> {
    use Operation::*;
    let time = now(db)?;
    let (id, expected) = match &op {
        UpdateTicket(p) => (&p.id, Some(p.expected_revision)),
        Review(p) => (&p.id, Some(p.expected_revision)),
        AddNote(a) => (&a.id, None),
        AddProject(p) => {
            project(p)?;
            let inserted = db.execute(
                "INSERT INTO projects(prefix,name) VALUES(?,?) ON CONFLICT(prefix) DO NOTHING",
                params![p.prefix, p.name],
            )?;
            ensure!(inserted==1,"Project prefix {} is already in use. Check list_projects before creating another project.",p.prefix);
            return Ok(json!(p));
        }
        CreateTicket(a) => {
            let project = a.project.clone();
            let seq: i64 = db
                .query_row(
                    "UPDATE projects SET seq=seq+1 WHERE prefix=? RETURNING seq",
                    [&project],
                    |r| r.get(0),
                )
                .context("Unknown project")?;
            let t = Ticket {
                id: format!("{project}-{seq}"),
                project,
                title: a.title.trim().into(),
                description: a.description.clone().unwrap_or_default(),
                priority: a.priority.clone().unwrap_or_else(|| "Normal".into()),
                status: a.status.clone().unwrap_or_else(|| "Backlog".into()),
                labels: a.labels.clone().unwrap_or_default(),
                created: time.clone(),
                updated: time,
                revision: 1,
            };
            insert(db, &t)?;
            return Ok(json!(Receipt {
                id: t.id,
                revision: 1,
                note: None
            }));
        }
        _ => anyhow::bail!("Not a write"),
    };
    let mut t = load(db, id)?;
    if let Some(rev) = expected {
        ensure!(rev == t.revision, Conflict(t.revision));
    }
    let old = t.status.clone();
    let make_note = |kind: String, text: String, urls: Vec<String>| Note {
        seq: 0,
        commit: None,
        ticket: t.id.clone(),
        author: author.into(),
        kind,
        text,
        urls,
        created: time.clone(),
    };
    let mut commit = None;
    let added = match op {
        UpdateTicket(p) => {
            commit = p.commit;
            ensure!(
                p.title.is_some()
                    || p.description.is_some()
                    || p.priority.is_some()
                    || p.status.is_some()
                    || p.labels.is_some(),
                "Empty update"
            );
            if let Some(v) = p.title {
                t.title = v.trim().into()
            }
            if let Some(v) = p.description {
                t.description = v
            }
            if let Some(v) = p.status {
                t.status = v
            }
            if let Some(v) = p.priority {
                t.priority = v
            }
            if let Some(v) = p.labels {
                t.labels = v
            }
            None
        }
        AddNote(a) => {
            let kind = a.kind.unwrap_or_else(|| "work".into());
            ensure!(
                matches!(kind.as_str(), "work" | "research" | "review"),
                "Expected work, research or review"
            );
            Some(append(
                db,
                make_note(kind, a.text, a.urls.unwrap_or_default()),
            )?)
        }
        Review(p) => {
            commit = p.commit;
            ensure!(
                author == "human" && old == "In review",
                "Only a human can approve a ticket in review"
            );
            t.status = "Done".into();
            Some(append(db, make_note("review".into(), p.text, vec![]))?)
        }
        _ => unreachable!(),
    };
    ensure!(
        commit.is_none() || (old != "Done" && t.status == "Done"),
        "Attach a commit only when changing status to Done"
    );
    if old != t.status {
        let mut change = make_note("status".into(), format!("{old} → {}", t.status), vec![]);
        change.commit = commit;
        append(db, change)?;
    }
    t.revision += 1;
    validate(&t)?;
    db.execute(
 "UPDATE tickets SET title=?, description=?, status=?, priority=?, labels=?, updated=?, revision=? WHERE id=?",
 params![t.title,t.description,t.status,t.priority,json!(t.labels).to_string(),time,t.revision,t.id]
 )?;
    Ok(json!(Receipt {
        id: t.id,
        revision: t.revision,
        note: added
    }))
}

// Versions that seeded DKT could save a create receipt with a null project.
// Keep retries of those requests compatible with explicit project selection.
fn migrate_legacy_projects(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM projects WHERE prefix='DKT' AND name='Docket' AND seq=0 AND NOT EXISTS (SELECT 1 FROM tickets WHERE project='DKT')",[])?;
    db.execute("UPDATE requests SET payload=json_set(payload,'$.input.project','DKT')
             WHERE json_extract(payload,'$.op')='create_ticket' AND json_extract(payload,'$.input.project') IS NULL
             AND json_extract(result,'$.id') LIKE 'DKT-%'",[])?;
    Ok(())
}

impl Store {
    pub fn open(path: &Path, changed: impl Fn(i64) + Send + Sync + 'static) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.execute_batch(include_str!("schema.sql"))?;
        if !db
            .prepare("SELECT * FROM notes")?
            .column_names()
            .contains(&"commit_ref")
        {
            db.execute("ALTER TABLE notes ADD COLUMN commit_ref TEXT", [])?;
        }
        if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 0 {
            let tx = db.transaction()?;
            migrate_legacy_projects(&tx)?;
            tx.pragma_update(None, "user_version", 1)?;
            tx.commit()?;
        }
        Ok(Self {
            db: Mutex::new(db),
            changed: Box::new(changed),
        })
    }
    pub fn reviews(&self) -> Result<i64> {
        count(&self.db.lock().unwrap())
    }
    pub fn run(&self, op: Operation, author: &str) -> Result<Value> {
        use Operation::*;
        let mut db = self.db.lock().unwrap();
        let request = match &op {
            ListProjects => return Ok(json!(projects(&db)?)),
            CreateTicket(a) => a.request_id.as_ref(),
            AddNote(a) => a.request_id.as_ref(),
            _ => None,
        }
        .map(|id| format!("{author}:{id}"));
        match op {
            SearchTickets(s) => return Ok(json!(search(&db, s)?)),
            GetTicket(a) => return Ok(json!(detail(&db, a)?)),
            _ => {}
        }
        let tx = db.transaction()?;
        let payload = json!(op).to_string();
        if let Some(key) = &request {
            ensure!(
                required(&key[author.len() + 1..], 128),
                "Invalid request ID"
            );
            if let Some((prev, result)) = tx
                .query_row(
                    "SELECT payload,result FROM requests WHERE key=?",
                    [key],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
            {
                ensure!(
                    prev == payload,
                    "Request ID already used for another operation"
                );
                return Ok(serde_json::from_str(&result)?);
            }
        }
        let result = write(&tx, op, author)?;
        if let Some(key) = request {
            tx.execute(
                "INSERT INTO requests VALUES(?,?,?)",
                params![key, payload, result.to_string()],
            )?;
        }
        let reviews = count(&tx)?;
        tx.commit()?;
        drop(db);
        (self.changed)(reviews);
        Ok(result)
    }
    pub fn export(&self) -> Result<Archive> {
        let db = self.db.lock().unwrap();
        Ok(Archive {
            version: 2,
            projects: projects(&db)?,
            tickets: all(&db, "SELECT * FROM tickets ORDER BY id", ticket)?,
            notes: all(&db, "SELECT * FROM notes ORDER BY seq", note)?,
            requests: all(&db, "SELECT * FROM requests ORDER BY key", |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?,
        })
    }
    pub fn restore(&self, a: Archive) -> Result<()> {
        ensure!(matches!(a.version, 1 | 2), "Unsupported archive version");
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        ensure!(
            tx.query_row("SELECT NOT EXISTS(SELECT 1 FROM projects)", [], |r| r
                .get::<_, bool>(0))?,
            "Restore requires an empty installation"
        );
        for p in a.projects {
            project(&p)?;
            tx.execute(
                "INSERT INTO projects(prefix,name) VALUES(?,?)",
                params![p.prefix, p.name],
            )?;
        }
        for t in a.tickets {
            let seq =
                t.id.strip_prefix(&format!("{}-", t.project))
                    .context("Project mismatch")?
                    .parse::<i64>()?;
            ensure!(
                seq > 0 && format!("{}-{seq}", t.project) == t.id,
                "Invalid ID"
            );
            insert(&tx, &t)?;
            tx.execute(
                "UPDATE projects SET seq=max(seq,?) WHERE prefix=?",
                params![seq, t.project],
            )?;
        }
        for n in a.notes {
            ensure!(
                n.seq > 0
                    && matches!(n.author.as_str(), "human" | "agent")
                    && matches!(n.kind.as_str(), "work" | "research" | "review" | "status"),
                "Invalid history"
            );
            append(&tx, n)?;
        }
        for (k, p, r) in a.requests {
            serde_json::from_str::<Receipt>(&r)?;
            tx.execute("INSERT INTO requests VALUES(?,?,?)", params![k, p, r])?;
        }
        if a.version == 1 {
            migrate_legacy_projects(&tx)?;
        }
        let mut stmt = tx.prepare("SELECT payload FROM requests")?;
        for payload in stmt.query_map([], |row| row.get::<_, String>(0))? {
            serde_json::from_str::<Operation>(&payload?)?;
        }
        drop(stmt);
        let reviews = count(&tx)?;
        tx.commit()?;
        drop(db);
        (self.changed)(reviews);
        Ok(())
    }
}
