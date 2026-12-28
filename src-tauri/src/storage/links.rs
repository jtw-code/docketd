use super::{all, append, load, Conflict};
use crate::model::{LinkChange, LinkedTicket, Note, Relation, TicketLink};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, Row};
use serde::Deserialize;
use serde_json::{json, Value};

impl Relation {
    fn inverse(self) -> Self {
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

    fn name(self) -> &'static str {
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
    fn key<'a>(self, id: &'a str, other: &'a str) -> (&'a str, &'static str, &'a str) {
        use Relation::*;
        match self {
            RelatedTo if id > other => (other, self.name(), id),
            DocumentedBy | BlockedBy | RequiredBy => (other, self.inverse().name(), id),
            _ => (id, self.name(), other),
        }
    }
}

fn relation(row: &Row) -> rusqlite::Result<Relation> {
    let name = row.get::<_, String>(1)?;
    Relation::deserialize(serde_json::Value::String(name)).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub(super) fn for_ticket(db: &Connection, id: &str) -> Result<Vec<LinkedTicket>> {
    let mut stmt = db.prepare_cached(
        "SELECT l.source, l.relation, t.id, t.title, t.status
         FROM ticket_links l JOIN tickets t
           ON t.id=CASE WHEN l.source=?1 THEN l.target ELSE l.source END
         WHERE l.source=?1 OR l.target=?1 ORDER BY l.relation, t.id, l.source",
    )?;
    let rows = stmt.query_map([id], |r| {
        let kind = relation(r)?;
        Ok(LinkedTicket {
            relation: if r.get::<_, String>(0)? == id {
                kind
            } else {
                kind.inverse()
            },
            id: r.get(2)?,
            title: r.get(3)?,
            status: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// Called inside the same write transaction as both revisions and activity entries.
pub(super) fn change(
    db: &Connection,
    input: &LinkChange,
    add: bool,
    author: &str,
    time: &str,
) -> Result<Value> {
    let ticket = load(db, &input.id)?;
    ensure!(
        ticket.revision == input.expected_revision,
        Conflict(ticket.revision)
    );
    let other = load(db, &input.target_id)?;
    ensure!(ticket.id != other.id, "Cannot link a ticket to itself");
    let key = input.relation.key(&ticket.id, &other.id);
    let sql = if add {
        "INSERT INTO ticket_links(source,relation,target) VALUES(?,?,?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM ticket_links WHERE source=? AND relation=? AND target=?"
    };
    let changed = db.execute(sql, key)? != 0;
    if changed {
        db.execute(
            "UPDATE tickets SET revision=revision+1, updated=? WHERE id IN (?,?)",
            params![time, ticket.id, other.id],
        )?;
        let action = if add { "Linked" } else { "Unlinked" };
        for (id, kind, target) in [
            (&ticket.id, input.relation, &other.id),
            (&other.id, input.relation.inverse(), &ticket.id),
        ] {
            let label = kind.name().replace('_', " ");
            append(
                db,
                Note {
                    seq: 0,
                    ticket: id.clone(),
                    author: author.into(),
                    kind: "link".into(),
                    text: format!("{action} · {id} {label} {target}"),
                    created: time.into(),
                    urls: vec![],
                    commit: None,
                },
            )?;
        }
    }
    Ok(json!({
        "id":ticket.id, "revision":ticket.revision+i64::from(changed),
        "target_id":other.id, "target_revision":other.revision+i64::from(changed),
        "relation":input.relation, "changed":changed
    }))
}

pub(super) fn export(db: &Connection) -> Result<Vec<TicketLink>> {
    all(
        db,
        "SELECT source,relation,target FROM ticket_links ORDER BY source,relation,target",
        |r| {
            Ok(TicketLink {
                id: r.get(0)?,
                relation: relation(r)?,
                target_id: r.get(2)?,
            })
        },
    )
}

pub(super) fn restore(db: &Connection, link: &TicketLink) -> Result<()> {
    let key = link.relation.key(&link.id, &link.target_id);
    db.execute(
        "INSERT INTO ticket_links(source,relation,target) VALUES(?,?,?)",
        key,
    )?;
    Ok(())
}
