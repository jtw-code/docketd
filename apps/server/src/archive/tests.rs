use super::*;
use docketed_core::{model::Actor, Caller};
use docketed_storage::Service;
use serde_json::{json, Value};

fn call(service: &Service, actor: &Actor, op: &str, input: Value) -> Result<Value> {
    let operation = serde_json::from_value(json!({"op":op,"input":input}))?;
    service.run_as(operation, actor)
}

fn service(path: &Path) -> Result<Service> {
    Ok(Service::new(Box::new(SqliteStore::open(path)?), |_| {}))
}

#[test]
fn recover_populated_workspace_with_assignment_views_and_retry_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source.sqlite3");
    let archive = dir.path().join("export.json");
    let target = dir.path().join("restored.sqlite3");
    let db = service(&source)?;
    let admin = Caller::Human.into();
    let owner = call(
        &db,
        &admin,
        "save_identity",
        json!({"name":"Ava","active":true}),
    )?;
    let agent = call(
        &db,
        &admin,
        "save_identity",
        json!({
            "name":"Codex", "instance":"Dev", "owner_id":owner["id"], "active":true
        }),
    )?;
    let actor = Actor {
        id: agent["id"].as_str().unwrap().to_owned(),
        owner_id: owner["id"].as_str().unwrap().to_owned(),
        origin: Caller::Agent,
    };
    call(
        &db,
        &admin,
        "add_project",
        json!({"name":"Archive test","prefix":"APP"}),
    )?;
    let create = json!({
        "project":"APP", "title":"Restore", "description":"Example", "target_version":"1.0.0-rc.1",
        "labels":["backend"],"request_id":"ticket-retry","assignee_id":actor.id
    });
    let created = call(&db, &actor, "create_ticket", create.clone())?;
    let note = json!({"id":"APP-1", "kind":"research", "text":"Research finding",
                      "urls":["https://example.org/source"], "request_id":"note-retry"});
    let added = call(&db, &actor, "add_note", note.clone())?;
    let commit = json!({"repository":"app", "hash":"1234567890abcdef1234567890abcdef12345678","branch":"main"});
    let closed = call(
        &db,
        &actor,
        "update_ticket",
        json!({
            "id":"APP-1", "status":"Done", "expected_revision":added["revision"], "commit":commit
        }),
    )?;
    call(
        &db,
        &admin,
        "create_ticket",
        json!({"project":"APP","title":"Follow up"}),
    )?;
    call(
        &db,
        &actor,
        "link_tickets",
        json!({
            "id":"APP-1", "target_id":"APP-2", "relation":"documents", "expected_revision":closed["revision"]
        }),
    )?;
    call(
        &db,
        &actor,
        "save_view",
        json!({
            "name":"Release", "pinned":true, "search":{"dql":"creator = myAgents()"}
        }),
    )?;

    // The backing store remains open during an online export.
    backup(&source, &archive)?;
    let mut snapshot = read(&archive)?;
    assert_eq!(snapshot.version, 11);
    assert_eq!(snapshot.tickets[0].id, "APP-1");
    assert_eq!(snapshot.tickets[0].assignee_id.as_ref(), Some(&actor.id));
    assert_eq!(
        snapshot.tickets[0].target_version.as_deref(),
        Some("1.0.0-rc.1")
    );
    assert_eq!(snapshot.tickets[0].closed_by.as_ref().unwrap().id, actor.id);
    assert_eq!(snapshot.saved_views[0].owner, actor.owner_id);
    assert_eq!(snapshot.links.len(), 1);
    assert_eq!(snapshot.requests.len(), 2);
    assert!(snapshot.notes.iter().any(|n| n.kind == "research"));
    assert!(snapshot.notes.iter().any(|n| json!(n.commit) == commit));
    assert_eq!(snapshot.project_counters["APP"], 2);
    assert_eq!(json!(snapshot), json!(db.export()?));

    // Recovered counters can legitimately exceed the largest surviving ID.
    snapshot.project_counters.insert("APP".into(), 41);
    fs::write(&archive, serde_json::to_vec(&snapshot)?)?;
    restore(&archive, &target)?;
    let recovered = service(&target)?;
    assert_eq!(json!(recovered.export()?), json!(snapshot));
    assert_eq!(call(&recovered, &actor, "create_ticket", create)?, created);
    assert_eq!(call(&recovered, &actor, "add_note", note)?, added);
    assert_eq!(json!(recovered.export()?), json!(snapshot));
    let next = call(
        &recovered,
        &admin,
        "create_ticket",
        json!({"project":"APP","title":"Next"}),
    )?;
    assert_eq!(next["id"], "APP-42");
    Ok(())
}

#[test]
fn refuses_overwrites_and_stale_sqlite_sidecars() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("db");
    let target = dir.path().join("target");
    let archive = dir.path().join("backup.json");
    assert!(backup(&db, &archive).is_err());
    assert!(!db.exists() && !archive.exists());
    drop(service(&db)?);
    backup(&db, &archive)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(archive.metadata()?.permissions().mode() & 0o077, 0);
    }
    let bytes = fs::read(&archive)?;
    assert!(backup(&db, &archive).is_err());
    assert_eq!(bytes, fs::read(&archive)?);
    assert!(restore(&archive, &db).is_err());
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = dir.path().join(format!("target{suffix}"));
        fs::write(&sidecar, b"keep")?;
        assert!(restore(&archive, &target).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read(&sidecar)?, b"keep");
        fs::remove_file(sidecar)?;
    }
    // A competing process can create the destination during a long export.
    assert!(publish(&target, |_| {
        fs::write(&target, b"existing")?;
        Ok(())
    })
    .is_err());
    assert_eq!(fs::read(&target)?, b"existing");
    Ok(())
}

#[test]
fn corrupt_or_incompatible_backups_never_publish_a_partial_database() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let archive = dir.path().join("bad.json");
    let target = dir.path().join("target");
    let mut snapshot = json!(service(Path::new(":memory:"))?.export()?);
    let verify = || run("verify", &[archive.display().to_string()]);
    let current = snapshot["version"].as_u64().unwrap();
    for version in [0, current + 1] {
        snapshot["version"] = json!(version);
        fs::write(&archive, serde_json::to_vec(&snapshot)?)?;
        assert!(verify().is_err());
        assert!(restore(&archive, &target).is_err());
        assert!(!target.exists());
    }
    snapshot["version"] = json!(current);
    snapshot["projects"] =
        json!([{"prefix":"APP","name":"First"},{"prefix":"APP","name":"Duplicate"}]);
    snapshot["project_counters"] = json!({"APP":1});
    fs::write(&archive, serde_json::to_vec(&snapshot)?)?;
    assert!(verify().is_err());
    assert!(restore(&archive, &target).is_err());
    assert!(!target.exists());
    fs::write(&archive, br#"{"version":"sensitive"}"#)?;
    assert!(!verify().unwrap_err().to_string().contains("sensitive"));
    assert!(restore(&archive, &target).is_err());
    assert!(!target.exists());
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}
