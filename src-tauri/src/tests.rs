use crate::{model::Operation, storage::Store};
use serde_json::{json, Value};
use std::path::Path;
fn call(db: &Store, op: &str, input: Value) -> anyhow::Result<Value> {
    let operation: Operation = serde_json::from_value(json!({"op":op,"input":input}))?;
    db.run(operation, "agent")
}
fn empty() -> Store {
    Store::open(Path::new(":memory:"), |_| {}).unwrap()
}
#[test]
fn relevance_and_history() {
    let db = empty();
    for status in ["Done", "In review"] {
        call(
            &db,
            "create_ticket",
            json!({"title":"Export job","labels":["api","files"],"status":status}),
        )
        .unwrap();
    }
    for (id, text) in [
        ("DKT-1", "Earlier decision: export retry is safe"),
        ("DKT-2", "New export retry evidence: greenlight"),
    ] {
        call(&db,"add_note",json!({"id":id,"text":format!("{} {text}","log ".repeat(2000)),"urls":["https://example.org/run"]})).unwrap();
    }
    let search = |v| call(&db, "search_tickets", v).unwrap();
    assert_eq!(
        search(json!({"query":"export retry"}))
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        search(json!({"query":"\"export retry\"","project":"DKT","status":"Done","label":"api"}))
            [0]["id"],
        "DKT-1"
    );
    assert!(search(json!({"query":"green*"}))[0]["excerpt"]
        .as_str()
        .unwrap()
        .contains("greenlight"));
    assert_eq!(search(json!({"query":"dkt-2"}))[0]["id"], "DKT-2");
    assert_eq!(search(json!({"label":"wrong"})), json!([]));
    assert_eq!(search(json!({"limit":1})).as_array().unwrap().len(), 1);
    let bad = call(
        &db,
        "update_ticket",
        json!({"id":"DKT-2","status":"Done","title":"","expected_revision":2}),
    );
    assert!(bad.is_err());
    let detail = call(&db, "get_ticket", json!({"id":"DKT-2"})).unwrap();
    assert_eq!(detail["notes"].as_array().unwrap().len(), 1);
    assert_eq!(db.reviews().unwrap(), 1);
    db.run(
        Operation::Review(crate::model::Review {
            commit: None,
            id: "DKT-2".into(),
            text: "Verified".into(),
            expected_revision: 2,
        }),
        "human",
    )
    .unwrap();
    assert_eq!(db.reviews().unwrap(), 0);
    assert_eq!(search(json!({"query":"Verified"}))[0]["status"], "Done");
}
#[test]
fn reopen_retry_conflict_and_restore() {
    let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let create = json!({"title":"Draft","request_id":"a"});
    let note = json!({"id":"DKT-1","text":"evidence","request_id":"b"});
    let db = Store::open(&file, |_| {}).unwrap();
    let first = call(&db, "create_ticket", create.clone()).unwrap();
    let receipt = call(&db, "add_note", note.clone()).unwrap();
    drop(db);
    let db = Store::open(&file, |_| {}).unwrap();
    assert_eq!(call(&db, "create_ticket", create).unwrap(), first);
    assert_eq!(call(&db, "add_note", note.clone()).unwrap(), receipt);
    assert!(call(
        &db,
        "add_note",
        json!({"id":"DKT-1","text":"different","request_id":"b"})
    )
    .is_err());
    assert!(call(
        &db,
        "update_ticket",
        json!({"id":"DKT-1","expected_revision":1,"title":"oops"})
    )
    .unwrap_err()
    .to_string()
    .contains('2'));
    call(
        &db,
        "update_ticket",
        json!({"id":"DKT-1","expected_revision":2,"title":"Published"}),
    )
    .unwrap();
    assert_eq!(
        call(&db, "search_tickets", json!({"query":"Draft"})).unwrap(),
        json!([])
    );
    let a = db.export().unwrap();
    let dest = empty();
    dest.restore(a.clone()).unwrap();
    assert_eq!(json!(dest.export().unwrap()), json!(a));
    assert!(dest.restore(a).is_err());
    assert_eq!(call(&dest, "add_note", note).unwrap(), receipt);
    assert_eq!(
        call(&dest, "create_ticket", json!({"title":"Next"})).unwrap()["id"],
        "DKT-2"
    );
    drop(db);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn upgrade_reopen_and_preserve_commit() {
    let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(include_str!("schema.sql")).unwrap();
    conn.execute_batch(include_str!("../../tests/fixture.sql"))
        .unwrap();
    drop(conn);
    let db = Store::open(&file, |_| {}).unwrap();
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
fn invalid_writes_and_history_cursor() {
    let db = empty();
    call(&db, "create_ticket", json!({"title":"One"})).unwrap();
    let id = "DKT-1";
    assert!(call(
        &db,
        "add_note",
        json!({"id":id,"text":"x","urls":["file:///etc/passwd"]})
    )
    .is_err());
    assert!(call(&db,"update_ticket",json!({"id":id,"expected_revision":1,"status":"Done","commit":{"hash":"wrong","repository":"a/b"}})).is_err());
    for i in 0..25 {
        call(
            &db,
            "add_note",
            json!({"id":id,"kind":"research","text":format!("Observation {i}")}),
        )
        .unwrap();
    }
    let d = call(&db, "get_ticket", json!({"id":id})).unwrap();
    assert_eq!(d["ticket"]["revision"], 26);
    assert_eq!(d["notes"].as_array().unwrap().len(), 20);
    let older = call(
        &db,
        "get_ticket",
        json!({"id":id,"before":d["next_before"]}),
    )
    .unwrap();
    assert_eq!(older["notes"].as_array().unwrap().len(), 5);
    assert_eq!(older["notes"][0]["text"], "Observation 4");
    let mut a = db.export().unwrap();
    a.notes
        .last_mut()
        .unwrap()
        .urls
        .push("javascript:alert(1)".into());
    let dest = empty();
    assert!(dest.restore(a).is_err());
    assert!(dest.export().unwrap().tickets.is_empty());
}
