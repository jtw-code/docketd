use docketed_storage::Provider;
use std::path::Path;
fn provider(path: &Path) -> Box<dyn Provider> {
    Box::new(super::SqliteStore::open(path).unwrap())
}
#[path = "../../storage/conformance/mod.rs"]
mod conformance;
use docketed_core::{model::Operation, Caller};
use docketed_storage::Service as Store;
fn open(path: &Path) -> Store {
    Store::new(provider(path), |_| {})
}
use serde_json::{json, Value};

fn call(db: &Store, op: &str, input: Value) -> anyhow::Result<Value> {
    let operation: Operation = serde_json::from_value(json!({"op":op,"input":input}))?;
    db.run(operation, Caller::Agent)
}
fn empty() -> Store {
    open(Path::new(":memory:"))
}
#[test]
fn upgrade_reopen_and_preserve_commit() {
    let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(include_str!("schema.sql")).unwrap();
    conn.execute_batch(include_str!("../../../tests/fixture.sql"))
        .unwrap();
    drop(conn);
    let db = open(&file);
    let id = "LAB-42";
    let commit = json!({"repository":"team/export","branch":"fix/retry","hash":"abcd123"});
    for (rev, status) in [(2, "In progress"), (3, "Done"), (4, "Backlog")] {
        let mut patch = json!({"id":id,"expected_revision":rev,"status":status});
        if rev == 3 {
            patch["commit"] = commit.clone();
        }
        call(&db, "update_ticket", patch).unwrap();
    }
    let archive = serde_json::to_vec(&db.export().unwrap()).unwrap();
    let dest = empty();
    dest.restore(serde_json::from_slice(&archive).unwrap())
        .unwrap();
    assert_eq!(
        archive,
        serde_json::to_vec(&dest.export().unwrap()).unwrap()
    );
    let detail = call(&dest, "get_ticket", json!({"id":id})).unwrap();
    assert_eq!(detail["notes"][1]["commit"], commit);
    assert_eq!(
        call(&dest, "search_tickets", json!({"query":"exponential"})).unwrap()[0]["id"],
        id
    );
    assert_eq!(
        call(
            &dest,
            "create_ticket",
            json!({"project":"LAB","title":"New"})
        )
        .unwrap()["id"],
        "LAB-43"
    );
    drop(db);
    std::fs::remove_file(file).unwrap();
}
#[test]
fn retire_only_unused_legacy_placeholder() {
    let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(include_str!("schema.sql")).unwrap();
    conn.execute("INSERT INTO projects VALUES('DKT','Docket',0)", [])
        .unwrap();
    drop(conn);
    let db = open(&file);
    assert!(db.export().unwrap().projects.is_empty());
    call(&db, "add_project", json!({"name":"Docket","prefix":"DKT"})).unwrap();
    drop(db);
    let db = open(&file);
    assert_eq!(db.export().unwrap().projects.len(), 1);
    let create = json!({"project":"DKT","title":"Existing","request_id":"legacy"});
    let first = call(&db, "create_ticket", create.clone()).unwrap();
    let mut a = db.export().unwrap();
    a.version = 1;
    let mut old: Value = serde_json::from_str(&a.requests[0].1).unwrap();
    old["input"]["project"] = Value::Null;
    a.requests[0].1 = old.to_string();
    let dest = empty();
    dest.restore(a).unwrap();
    assert_eq!(call(&dest, "create_ticket", create).unwrap(), first);
    drop(db);
    std::fs::remove_file(file).unwrap();
}
