mod activity;
mod audit;
mod auth;
mod dashboards;
mod dql;
mod identities;
#[path = "storage/links.rs"]
mod links;
mod migrations;
mod search;
#[cfg(test)]
mod tests;
mod views;
use anyhow::{ensure, Context, Result};
use docketed_core::{model::*, *};
use docketed_storage::auth::{Access, Forbidden};
use docketed_storage::{
    ArchiveStore, IdentityRepository, Outcome, ProjectRepository, TicketRepository,
    TransactionalWriter, ViewRepository,
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use search::search;
use semver::Version;
use serde_json::{json, Value};
use std::{path::Path, sync::Mutex};

pub struct SqliteStore {
    db: Mutex<Connection>,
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
        target_version: r.get(10)?,
        created_by: activity::read(r, 11)?,
        updated_by: activity::read(r, 12)?,
        reviewed_by: activity::read(r, 13)?,
        closed_by: activity::read(r, 14)?,
        assignee_id: r.get(15)?,
        pull_request_url: r.get(16)?,
        target_branch: r.get(17)?,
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
        actor: activity::read(r, 8)?,
        previous_assignee_id: r.get(9)?,
        assignee_id: r.get(10)?,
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
    // A later page may contain the close. Never attach an older closure's
    // commit to a ticket that has been reopened and closed without one.
    let closing_commit = if ticket.status == "Done" {
        db.query_row(
            "SELECT commit_ref FROM notes WHERE ticket=? AND kind='status' ORDER BY seq DESC LIMIT 1",
            [&ticket.id],
            |r| r.get::<_, Option<String>>(0),
        ).optional()?.flatten().map(|raw| serde_json::from_str(&raw)).transpose()?
    } else {
        None
    };
    Ok(Detail {
        links: links::for_ticket(db, &ticket.id)?,
        ticket,
        closing_commit,
        notes,
        next_before,
    })
}
fn insert(db: &Connection, t: &Ticket) -> Result<()> {
    validate(t)?;
    db.execute(
        "INSERT INTO tickets(id,project,title,description,status,priority,labels,created,updated,revision,target_version,created_by,updated_by,reviewed_by,closed_by,assignee_id,pull_request_url,target_branch) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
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
            t.revision,
            t.target_version,
            activity::encode(t.created_by.as_ref()),activity::encode(t.updated_by.as_ref()),activity::encode(t.reviewed_by.as_ref()),activity::encode(t.closed_by.as_ref()),t.assignee_id,t.pull_request_url,t.target_branch
        ],
    )?;
    Ok(())
}
fn append(db: &Connection, mut n: Note) -> Result<Note> {
    validate_note(&n)?;
    db.execute(
        "INSERT INTO notes(seq,ticket,author,kind,body,urls,created,commit_ref,actor,previous_assignee_id,assignee_id) VALUES(NULLIF(?,0),?,?,?,?,?,?,?,?,?,?)",
        params![
            n.seq,
            n.ticket,
            n.author,
            n.kind,
            n.text,
            json!(n.urls).to_string(),
            n.created,
            n.commit.as_ref().map(|v| json!(v).to_string()),
            activity::encode(n.actor.as_ref()),n.previous_assignee_id,n.assignee_id
        ],
    )?;
    n.seq = db.last_insert_rowid();
    Ok(n)
}
fn write(db: &Connection, op: Operation, actor: &Actor) -> Result<Value> {
    let author = actor.origin.as_str();
    use Operation::*;
    if let SaveIdentity(input) = op {
        return Ok(json!(identities::save(db, input)?));
    }
    if matches!(op, SaveView(_) | DeleteView(_)) {
        return views::write(db, op, &actor.owner_id);
    }
    let time = now(db)?;
    let (id, expected) = match &op {
        LinkTickets(p) | UnlinkTickets(p) => {
            return links::change(db, p, matches!(op, LinkTickets(_)), actor, &time);
        }
        AssignTicket(p) => (&p.id, Some(p.expected_revision)),
        UnassignTicket(p) => (&p.id, Some(p.expected_revision)),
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
            let mut t = Ticket {
                created_by: Some(actor.clone()),
                updated_by: Some(actor.clone()),
                closed_by: if a.status.as_deref() == Some("Done") {
                    Some(actor.clone())
                } else {
                    None
                },
                reviewed_by: None,
                assignee_id: None,
                id: format!("{project}-{seq}"),
                project,
                title: a.title.trim().into(),
                pull_request_url: a.pull_request_url.clone(),
                target_branch: a.target_branch.clone(),
                target_version: a
                    .target_version
                    .as_deref()
                    .map(target_version)
                    .transpose()?,
                description: a.description.clone().unwrap_or_default(),
                priority: a.priority.clone().unwrap_or_else(|| "Normal".into()),
                status: a.status.clone().unwrap_or_else(|| "Backlog".into()),
                labels: a.labels.clone().unwrap_or_default(),
                created: time.clone(),
                updated: time.clone(),
                revision: 1,
            };
            insert(db, &t)?;
            if let Some(assignee) = &a.assignee_id {
                activity::assign(db, &mut t, actor, &time, Some(assignee.clone()))?;
                db.execute(
                    "UPDATE tickets SET assignee_id=? WHERE id=?",
                    params![assignee, t.id],
                )?;
            }
            activity::record(db, &t.id, 1, &time, actor, "create")?;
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
    let ticket_id = t.id.clone();
    let make_note = |kind: String, text: String, urls: Vec<String>| Note {
        seq: 0,
        commit: None,
        ticket: ticket_id.clone(),
        actor: Some(actor.clone()),
        previous_assignee_id: None,
        assignee_id: None,
        author: author.into(),
        kind,
        text,
        urls,
        created: time.clone(),
    };
    let mut commit = None;
    let action = match &op {
        AssignTicket(_) | UnassignTicket(_) => "assign",
        Review(_) => "review",
        AddNote(_) => "note",
        _ => "update",
    };
    let added = match op {
        AssignTicket(p) => {
            ensure!(
                !p.assignee_id.is_empty(),
                "Use unassign_ticket to remove an assignment"
            );
            activity::assign(db, &mut t, actor, &time, Some(p.assignee_id))?;
            None
        }
        UnassignTicket(_) => {
            activity::assign(db, &mut t, actor, &time, None)?;
            None
        }
        UpdateTicket(p) => {
            commit = p.commit;
            ensure!(
                p.title.is_some()
                    || p.description.is_some()
                    || p.target_version.is_some()
                    || p.pull_request_url.is_some()
                    || p.target_branch.is_some()
                    || p.priority.is_some()
                    || p.status.is_some()
                    || p.assignee_id.is_some()
                    || p.labels.is_some(),
                "Empty update"
            );
            if let Some(v) = p.assignee_id {
                activity::assign(db, &mut t, actor, &time, (!v.is_empty()).then_some(v))?;
            }
            if let Some(v) = p.title {
                t.title = v.trim().into()
            }
            if let Some(v) = p.description {
                t.description = v
            }
            if let Some(url) = p.pull_request_url {
                let next = (!url.is_empty()).then_some(url);
                if next != t.pull_request_url {
                    // A replacement PR can target a different branch or repository.
                    t.target_branch = None;
                }
                t.pull_request_url = next;
            }
            if let Some(branch) = p.target_branch {
                t.target_branch = (!branch.is_empty()).then_some(branch);
            }
            if let Some(v) = p.target_version {
                t.target_version = if v.is_empty() {
                    None
                } else {
                    Some(target_version(&v)?)
                };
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
            t.reviewed_by = Some(actor.clone());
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
        t.closed_by = (t.status == "Done").then(|| actor.clone());
        if t.status != "Done" {
            t.reviewed_by = None;
        }
        let mut change = make_note("status".into(), format!("{old} → {}", t.status), vec![]);
        change.commit = commit;
        append(db, change)?;
    }
    t.revision = t
        .revision
        .checked_add(1)
        .context("Ticket revision exhausted")?;
    validate(&t)?;
    db.execute(
 "UPDATE tickets SET title=?, description=?, status=?, priority=?, labels=?, updated=?, revision=?, target_version=?, assignee_id=?,updated_by=?,reviewed_by=?,closed_by=?,pull_request_url=?,target_branch=? WHERE id=?",
 params![t.title,t.description,t.status,t.priority,json!(t.labels).to_string(),time,t.revision,t.target_version,t.assignee_id,json!(actor).to_string(),activity::encode(t.reviewed_by.as_ref()),activity::encode(t.closed_by.as_ref()),t.pull_request_url,t.target_branch,t.id]
 )?;
    activity::record(db, &t.id, t.revision, &time, actor, action)?;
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

impl SqliteStore {
    pub fn open(path: &Path) -> Result<Self> {
        let mut db = Connection::open(path)?;
        migrations::migrate(&mut db)?;
        // Use semantic precedence so 0.10.0 follows 0.9.0 and release candidates sort first.
        db.create_collation("release_version", |a, b| {
            match (Version::parse(a), Version::parse(b)) {
                (Ok(a), Ok(b)) => a.cmp(&b),
                _ => a.cmp(b),
            }
        })?;
        Ok(Self { db: Mutex::new(db) })
    }
    fn connection(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| anyhow::anyhow!("SQLite connection unavailable"))
    }
}
impl ProjectRepository for SqliteStore {
    fn projects(&self) -> Result<Vec<Project>> {
        projects(&*self.connection()?)
    }
}
impl IdentityRepository for SqliteStore {
    fn visible_users(&self, access: &Access) -> Result<Vec<Identity>> {
        match &access.projects {
            None => self.identities(),
            Some(scope) => auth::visible_users(&*self.connection()?, scope, &access.actor.owner_id),
        }
    }
    fn identities(&self) -> Result<Vec<Identity>> {
        identities::list(&*self.connection()?)
    }
}
impl ViewRepository for SqliteStore {
    fn saved_views(&self, owner: &str) -> Result<Vec<SavedView>> {
        views::list(&*self.connection()?, owner)
    }
    fn dashboards(&self, owner: &str) -> Result<Vec<Dashboard>> {
        dashboards::list(&*self.connection()?, Some(owner))
    }
}
impl TicketRepository for SqliteStore {
    fn reviews(&self) -> Result<i64> {
        count(&*self.connection()?)
    }
    fn detail(&self, a: Lookup) -> Result<Detail> {
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        let value = detail(&tx, a)?;
        tx.commit()?;
        Ok(value)
    }
    fn aggregate(
        &self,
        aggregate: Aggregate,
        query: Option<docketed_query::Query>,
        scope: Option<&[String]>,
    ) -> Result<Vec<Bucket>> {
        search::aggregate(&*self.connection()?, aggregate, query, scope)
    }
    fn search(
        &self,
        s: Search,
        query: Option<docketed_query::Query>,
        scope: Option<&[String]>,
    ) -> Result<Vec<Hit>> {
        search(&*self.connection()?, s, query, scope)
    }
    fn labels(&self, scope: Option<&[String]>) -> Result<Vec<String>> {
        list_values(&*self.connection()?, "SELECT DISTINCT value COLLATE NOCASE FROM tickets, json_each(labels) WHERE (?1 IS NULL OR project IN (SELECT value FROM json_each(?1))) ORDER BY 1",scope)
    }
    fn target_versions(&self, scope: Option<&[String]>) -> Result<Vec<String>> {
        list_values(&*self.connection()?, "SELECT DISTINCT target_version FROM tickets WHERE target_version IS NOT NULL AND (?1 IS NULL OR project IN (SELECT value FROM json_each(?1))) ORDER BY target_version COLLATE release_version",scope)
    }
}
fn list_values(db: &Connection, sql: &str, scope: Option<&[String]>) -> Result<Vec<String>> {
    let mut statement = db.prepare(sql)?;
    let rows = statement.query_map([scope.map(serde_json::to_string).transpose()?], |r| {
        r.get(0)
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
impl TransactionalWriter for SqliteStore {
    fn record(
        &self,
        access: &Access,
        activity: &docketed_storage::audit::Activity,
        outcome: &'static str,
    ) -> Result<()> {
        let mut db = self.connection()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        audit::append(
            &tx,
            Some(access),
            None,
            activity.action,
            activity.resource.as_deref(),
            outcome,
        )?;
        tx.commit()?;
        Ok(())
    }
    fn write(&self, op: Operation, access: &Access) -> Result<Outcome> {
        access.authorize(&op)?;
        let activity = docketed_storage::audit::Activity::from_operation(&op);
        let caller = &access.actor;
        let request = op.request_key(caller)?;
        let mut db = self.connection()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        caller.check(&identities::require_active(&tx, &caller.id)?)?;
        auth::recheck(&tx, access)?;
        if let Operation::SaveIdentity(input) = &op {
            auth::identity_edit(&tx, access, input)?;
        }
        if matches!(op, Operation::SaveView(_) | Operation::DeleteView(_)) {
            let visible = match &access.projects {
                Some(scope) => auth::visible_users(&tx, scope, &caller.owner_id)?,
                None => Vec::new(),
            };
            let view_id = match &op {
                Operation::SaveView(v) => {
                    ensure!(access.view_search_visible(&v.search, &visible), Forbidden);
                    v.id.as_deref()
                }
                Operation::DeleteView(v) => Some(v.id.as_str()),
                _ => unreachable!(),
            };
            if let Some(id) = view_id {
                ensure!(
                    views::list(&tx, &caller.owner_id)?
                        .iter()
                        .any(|v| v.id == id
                            && v.owner == caller.owner_id
                            && access.view_visible(v, &visible)
                            && (v.shared_with.is_empty() || access.can_share_views())),
                    Forbidden
                );
            }
        }
        let payload = json!(op).to_string();
        if let Some(key) = &request {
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
                let value = serde_json::from_str(&result)?;
                audit::write(&tx, access, &activity, &value, "replayed")?;
                tx.commit()?;
                return Ok(Outcome::Unchanged(value));
            }
        }
        if access.credential_id.is_some() {
            let assignment = match &op {
                Operation::CreateTicket(a) => {
                    a.assignee_id.as_deref().map(|id| (a.project.as_str(), id))
                }
                Operation::UpdateTicket(a) => {
                    a.assignee_id.as_deref().map(|id| (a.id.as_str(), id))
                }
                Operation::AssignTicket(a) => Some((a.id.as_str(), a.assignee_id.as_str())),
                _ => None,
            };
            if let Some((project, id)) = assignment.filter(|(_, id)| !id.is_empty()) {
                let prefix = project.split('-').next().unwrap().to_ascii_uppercase();
                ensure!(
                    auth::visible_users(&tx, &[prefix], &caller.owner_id)?
                        .iter()
                        .any(|person| person.id == id),
                    Forbidden
                );
            }
        }
        let result = match op {
            Operation::SaveDashboard(_) | Operation::DeleteDashboard(_) => {
                dashboards::write(&tx, op, access)?
            }
            _ => write(&tx, op, caller)?,
        };
        audit::write(
            &tx,
            access,
            &activity,
            &result,
            if result["changed"] == false {
                "unchanged"
            } else {
                "ok"
            },
        )?;
        if let Some(key) = request {
            tx.execute(
                "INSERT INTO requests VALUES(?,?,?)",
                params![key, payload, result.to_string()],
            )?;
        }
        let reviews = count(&tx)?;
        tx.commit()?;
        if result["changed"] == false {
            return Ok(Outcome::Unchanged(result));
        }
        Ok(Outcome::Committed {
            value: result,
            reviews,
        })
    }
}
impl ArchiveStore for SqliteStore {
    fn export(&self) -> Result<Archive> {
        let mut conn = self.connection()?;
        let db = conn.transaction()?;
        let archive = Archive {
            version: migrations::ARCHIVE_VERSION,
            activity: activity::export(&db)?,
            identities: identities::list(&db)?,
            saved_views: views::export(&db)?,
            dashboards: dashboards::list(&db, None)?,
            project_counters: all(&db, "SELECT prefix,seq FROM projects", |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .into_iter()
            .collect(),
            links: links::export(&db)?,
            projects: projects(&db)?,
            tickets: all(&db, "SELECT * FROM tickets ORDER BY id", ticket)?,
            notes: all(&db, "SELECT * FROM notes ORDER BY seq", note)?,
            requests: all(&db, "SELECT * FROM requests ORDER BY key", |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?,
        };
        if !db.is_readonly("main")? {
            audit::append(&db, None, None, "export", None, "ok")?;
        }
        db.commit()?;
        Ok(archive)
    }
    fn restore(&self, a: Archive) -> Result<i64> {
        migrations::validate_archive(&a)?;
        let mut db = self.connection()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            tx.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM projects)
                    AND NOT EXISTS(SELECT 1 FROM requests)
                    AND NOT EXISTS(SELECT 1 FROM auth_credentials)
                    AND NOT EXISTS(SELECT 1 FROM auth_grants)
                    AND NOT EXISTS(SELECT 1 FROM saved_views)
                    AND NOT EXISTS(SELECT 1 FROM dashboards)
                    AND NOT EXISTS(SELECT 1 FROM identities WHERE id <> ?)",
                [Caller::DEFAULT_OWNER],
                |r| r.get::<_, bool>(0)
            )?,
            "Restore requires an empty installation"
        );
        identities::restore(&tx, &a.identities, a.version)?;
        for p in a.projects {
            project(&p)?;
            tx.execute(
                "INSERT INTO projects(prefix,name,seq) VALUES(?,?,?)",
                params![
                    p.prefix,
                    p.name,
                    a.project_counters
                        .get(&p.prefix)
                        .copied()
                        .unwrap_or_default()
                ],
            )?;
        }
        for t in a.tickets {
            for actor in [&t.created_by, &t.updated_by, &t.reviewed_by, &t.closed_by]
                .into_iter()
                .flatten()
            {
                actor.check(&identities::get(&tx, &actor.id)?)?;
            }
            let seq = migrations::ticket_sequence(&t)?;
            insert(&tx, &t)?;
            tx.execute(
                "UPDATE projects SET seq=max(seq,?) WHERE prefix=?",
                params![seq, t.project],
            )?;
        }
        for link in a.links {
            links::restore(&tx, &link)?;
        }
        for mut view in a.saved_views {
            // Never infer a share from fields injected into an older archive.
            if a.version < 9 {
                view.shared_with.clear();
            }
            views::restore(&tx, &view)?;
        }
        for dashboard in a.dashboards {
            dashboards::restore(&tx, &dashboard)?;
        }
        for entry in a.activity {
            activity::restore(&tx, entry)?;
        }
        for n in a.notes {
            if let Some(actor) = &n.actor {
                actor.check(&identities::get(&tx, &actor.id)?)?;
                ensure!(
                    actor.origin.as_str() == n.author,
                    "Note author origin mismatch"
                );
            }
            ensure!(
                n.seq > 0
                    && matches!(n.author.as_str(), "human" | "agent")
                    && matches!(
                        n.kind.as_str(),
                        "work" | "research" | "review" | "status" | "link" | "assignment"
                    ),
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
        audit::append(&tx, None, None, "restore", None, "ok")?;
        tx.commit()?;
        Ok(reviews)
    }
}
