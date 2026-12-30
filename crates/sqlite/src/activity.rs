//! Attribution is populated by the service's trusted caller, never by patches.
use super::{all, append, identities};
use anyhow::{ensure, Result};
use docketed_core::{
    model::{Activity, Actor, Note, Ticket},
    Caller,
};
use rusqlite::{params, Connection, Row};
use serde_json::json;

pub(super) fn read(row: &Row, index: usize) -> rusqlite::Result<Option<Actor>> {
    row.get::<_, Option<String>>(index)?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })
}

pub(super) fn encode(actor: Option<&Actor>) -> Option<String> {
    actor.map(|a| json!(a).to_string())
}

pub(super) fn record(
    db: &Connection,
    id: &str,
    revision: i64,
    time: &str,
    actor: &Actor,
    action: &str,
) -> Result<()> {
    db.execute("INSERT INTO activity(ticket,revision,created,actor_id,owner_id,origin,action) VALUES(?,?,?,?,?,?,?)",
        params![id,revision,time,actor.id,actor.owner_id,actor.origin.as_str(),action])?;
    Ok(())
}

pub(super) fn export(db: &Connection) -> Result<Vec<Activity>> {
    let sql = "SELECT ticket,revision,created,actor_id,owner_id,origin,action
               FROM activity ORDER BY ticket,revision";
    all(db, sql, |r| {
        let origin = match r.get::<_, String>(5)?.as_str() {
            "human" => Caller::Human,
            "agent" => Caller::Agent,
            _ => return Err(rusqlite::Error::InvalidQuery),
        };
        Ok(Activity {
            ticket: r.get(0)?,
            revision: r.get(1)?,
            created: r.get(2)?,
            actor: Actor {
                id: r.get(3)?,
                owner_id: r.get(4)?,
                origin,
            },
            action: r.get(6)?,
        })
    })
}

pub(super) fn restore(db: &Connection, item: Activity) -> Result<()> {
    item.actor.check(&identities::get(db, &item.actor.id)?)?;
    let current: i64 = db.query_row(
        "SELECT revision FROM tickets WHERE id=?",
        [&item.ticket],
        |r| r.get(0),
    )?;
    ensure!(
        item.revision <= current,
        "Activity revision exceeds current ticket revision"
    );
    record(
        db,
        &item.ticket,
        item.revision,
        &item.created,
        &item.actor,
        &item.action,
    )
}

pub(super) fn assign(
    db: &Connection,
    t: &mut Ticket,
    actor: &Actor,
    time: &str,
    next: Option<String>,
) -> Result<()> {
    if t.assignee_id == next {
        return Ok(());
    }
    let text = match &next {
        Some(id) => {
            let person = identities::require_active(db, id)?;
            let label = if let Some(owner) = person.owner_id {
                let owner = identities::get(db, &owner)?;
                format!(
                    "{} · {} · {}",
                    person.name,
                    person.instance.as_deref().unwrap_or("Agent"),
                    owner.name
                )
            } else {
                person.name
            };
            format!("Assigned to {label}")
        }
        None => String::from("Unassigned"),
    };
    append(
        db,
        Note {
            seq: 0,
            ticket: t.id.clone(),
            text,
            created: time.into(),
            kind: "assignment".into(),
            author: actor.origin.as_str().into(),
            actor: Some(actor.clone()),
            commit: None,
            urls: vec![],
            previous_assignee_id: t.assignee_id.clone(),
            assignee_id: next.clone(),
        },
    )?;
    t.assignee_id = next;
    Ok(())
}
