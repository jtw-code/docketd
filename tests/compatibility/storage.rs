// Compiled inside the disposable docketed-sqlite integration-test target.
use anyhow::Result;
use docketed_core::{
    model::{Archive, Operation},
    Caller,
};
use docketed_sqlite::SqliteStore;
use docketed_storage::{ArchiveStore, Service};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;

const DATE: &str = "2026-12-01T02:00:00Z";

// Shapes from the tagged model.rs and storage.rs. In particular the serialized
// retry payload includes null optionals. Neither format contained a counter map.
fn legacy(version: u32) -> Value {
    let (project, name) = if version == 1 {
        ("DKT", "Docket")
    } else {
        ("EXP", "Exports")
    };
    let id = format!("{project}-1");
    let create = json!({"op":"create_ticket","input":{
      "title":"Export retry","project":(version==2).then_some(project),"description":"Draft",
      "labels":null,"priority":null,"status":null,"request_id":"create"
    }});
    let append = json!({"op":"add_note","input":{"id":id,"kind":"research","text":"Retry evidence: circuitbreaker",
   "urls":["https://example.org/source"],"request_id":"research"}});
    let note = json!({"seq":1,"author":"agent","ticket":id,"text":append["input"]["text"],
   "urls":append["input"]["urls"],"kind":"research","created":DATE,"commit":null});
    json!({
      "version":version,"projects":[{"prefix":project,"name":name}],
      "tickets":[{"id":id,"project":project,"title":"Export retry","description":"Draft","priority":"Normal",
                 "status":"Backlog","revision":2,"created":DATE,"updated":DATE,"labels":[]}],
      "notes":[note],
      "requests":[
        ["agent:create",create.to_string(),json!({"id":id,"revision":1,"note":null}).to_string()],
        ["agent:research",append.to_string(),json!({"id":id,"revision":2,"note":note}).to_string()]
      ]
    })
}

fn legacy_db(path: &Path, archive: &Archive) -> Result<()> {
    let db = Connection::open(path)?;
    // Both tags use the same initial tables and FTS triggers. The first tag
    // additionally pre-seeded DKT. This fixture contains one used project.
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
    db.execute_batch(include_str!("../src/schema.sql"))?;
    db.execute("ALTER TABLE notes ADD COLUMN commit_ref TEXT", [])?;
    db.pragma_update(None, "user_version", archive.version - 1)?;
    let p = &archive.projects[0];
    let t = &archive.tickets[0];
    let n = &archive.notes[0];
    db.execute(
        "INSERT INTO projects VALUES(?,?,1)",
        params![p.prefix, p.name],
    )?;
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
    db.execute(
        "INSERT INTO notes VALUES(?,?,?,?,?,?,?,NULL)",
        params![
            n.seq,
            n.ticket,
            n.author,
            n.kind,
            n.text,
            json!(n.urls).to_string(),
            n.created
        ],
    )?;
    for (key, payload, result) in &archive.requests {
        db.execute(
            "INSERT INTO requests VALUES(?,?,?)",
            params![key, payload, result],
        )?;
    }
    Ok(())
}

fn verify(store: SqliteStore, archive: &Archive) -> Result<()> {
    let project = &archive.projects[0].prefix;
    let id = &archive.tickets[0].id;
    let service = Service::new(Box::new(store), |_| {});
    let run = |op: Value| service.run(serde_json::from_value::<Operation>(op)?, Caller::Agent);
    for (_, payload, result) in &archive.requests {
        let mut payload: Value = serde_json::from_str(payload)?;
        if payload["op"] == "create_ticket" {
            payload["input"]["project"] = json!(project);
        }
        assert_eq!(run(payload)?, serde_json::from_str::<Value>(result)?);
    }
    let detail = run(json!({"op":"get_ticket","input":{"id":id}}))?;
    assert_eq!(detail["ticket"]["revision"], 2);
    assert!(detail["ticket"]["created_by"].is_null());
    assert_eq!(detail["notes"], json!(archive.notes));
    let hits = run(json!({"op":"search_tickets","input":{"query":"circuitbreaker"}}))?;
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["id"], *id);
    let next = run(json!({"op":"create_ticket","input":{"title":"Next","project":project}}))?;
    assert_eq!(next["id"], format!("{project}-2"));
    Ok(())
}

#[test]
fn both_tagged_formats_preserve_project_history_requests_and_sequence() -> Result<()> {
    for version in [1, 2] {
        let original = legacy(version);
        let archive: Archive = serde_json::from_value(original.clone())?;
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&path)?;
        let db = path.join("history.db");
        legacy_db(&db, &archive)?;
        let migrated = SqliteStore::open(&db)?;
        let restored = SqliteStore::open(Path::new(":memory:"))?;
        restored.restore(serde_json::from_value(original)?)?;
        assert_eq!(json!(migrated.export()?), json!(restored.export()?));
        drop(migrated);
        verify(SqliteStore::open(&db)?, &archive)?;
        verify(restored, &archive)?;
    }
    Ok(())
}

#[test]
fn unused_legacy_default_is_removed_on_import() -> Result<()> {
    let store = SqliteStore::open(Path::new(":memory:"))?;
    store.restore(serde_json::from_value(json!({
    "version":1,"projects":[{"prefix":"DKT","name":"Docket"}],"tickets":[],"notes":[],"requests":[]
    }))?)?;
    assert!(store.export()?.projects.is_empty());
    Ok(())
}
