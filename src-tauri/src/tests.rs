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
fn add_project(db: &Store) {
    call(
        db,
        "add_project",
        json!({"prefix":"DKT","name":"Test project"}),
    )
    .unwrap();
}
#[test]
fn relevance_and_history() {
    let db = empty();
    add_project(&db);
    for status in ["Done", "In review"] {
        call(
            &db,
            "create_ticket",
            json!({"project":"DKT","title":"Export job","labels":["api","files"],"status":status}),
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
    let create = json!({"project":"DKT","title":"Draft","request_id":"a"});
    let note = json!({"id":"DKT-1","text":"evidence","request_id":"b"});
    let db = Store::open(&file, |_| {}).unwrap();
    add_project(&db);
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
        call(
            &dest,
            "create_ticket",
            json!({"project":"DKT","title":"Next"})
        )
        .unwrap()["id"],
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
    add_project(&db);
    call(&db, "create_ticket", json!({"project":"DKT","title":"One"})).unwrap();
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

#[test]
fn no_implicit_project_or_ticket_destination() {
    let db = empty();
    assert_eq!(db.run(Operation::ListProjects, "agent").unwrap(), json!([]));
    let backup = db.export().unwrap();
    let restored = empty();
    restored.restore(backup).unwrap();
    assert!(restored.export().unwrap().projects.is_empty());
    add_project(&db);
    assert!(call(&db, "create_ticket", json!({"title":"Needs project"})).is_err());
    assert!(call(
        &db,
        "create_ticket",
        json!({"title":"Unknown project","project":"XYZ"})
    )
    .is_err());
    assert!(db.export().unwrap().tickets.is_empty());
    assert!(db.restore(restored.export().unwrap()).is_err());
}
#[test]
fn retire_only_unused_legacy_placeholder() {
    let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(include_str!("schema.sql")).unwrap();
    conn.execute("INSERT INTO projects VALUES('DKT','Docket',0)", [])
        .unwrap();
    drop(conn);
    let db = Store::open(&file, |_| {}).unwrap();
    assert!(db.export().unwrap().projects.is_empty());
    call(&db, "add_project", json!({"name":"Docket","prefix":"DKT"})).unwrap();
    drop(db);
    let db = Store::open(&file, |_| {}).unwrap();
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

#[test]
fn partial_search_and_exact_phrases() {
    let db = empty();
    add_project(&db);
    for title in [
        "Authentication design",
        "Reauthentication path",
        "Export worker",
    ] {
        call(&db, "create_ticket", json!({"title":title,"project":"DKT"})).unwrap();
    }
    let find = |q: &str| call(&db, "search_tickets", json!({"query":q})).unwrap();
    assert_eq!(find("auth")[0]["id"], "DKT-1");
    assert_eq!(find("auth").as_array().unwrap().len(), 2);
    assert_eq!(find("auth*").as_array().unwrap().len(), 1);
    assert_eq!(find("thent").as_array().unwrap().len(), 2);
    assert_eq!(find("au").as_array().unwrap().len(), 1);
    assert_eq!(find("thent de")[0]["id"], "DKT-1");
    assert_eq!(find("thent \"path\"")[0]["id"], "DKT-2");
    assert_eq!(find("\"auth\""), json!([]));
    assert_eq!(
        find("\"authentication design\"").as_array().unwrap().len(),
        1
    );
    assert_eq!(find("DKT-")[0]["id"], "DKT-3");
    assert_eq!(find("dkt-2").as_array().unwrap().len(), 1);
    assert_eq!(find("auth export"), json!([]));
    assert_eq!(
        call(
            &db,
            "search_tickets",
            json!({"query":"auth export","match_any":true})
        )
        .unwrap()
        .as_array()
        .unwrap()
        .len(),
        3
    );
    call(
        &db,
        "add_note",
        json!({"id":"DKT-3","text":format!("{}CircuitBreaker","old ".repeat(500))}),
    )
    .unwrap();
    assert!(find("breaker")[0]["excerpt"]
        .as_str()
        .unwrap()
        .contains("Breaker"));
    call(
        &db,
        "update_ticket",
        json!({"id":"DKT-1","title":"Other","expected_revision":1}),
    )
    .unwrap();
    assert_eq!(find("thent").as_array().unwrap().len(), 1);
    for q in ["*", "-", "OR", "()", "a+b", "\"", "@*", "x OR y", "\"%\""] {
        find(q);
    }
}

#[test]
fn filters_sort_and_page_before_returning_hits() {
    let db = empty();
    add_project(&db);
    for (title, priority) in [("Zulu", "Low"), ("alpha", "High"), ("Bravo", "Urgent")] {
        call(
            &db,
            "create_ticket",
            json!({"project":"DKT","priority":priority,"title":title,"labels":["Web"]}),
        )
        .unwrap();
    }
    let id = "DKT-2";
    call(
        &db,
        "add_note",
        json!({"id":id,"kind":"research","urls":["https://example.org"],"text":"New decision"}),
    )
    .unwrap();
    call(&db,"update_ticket",json!({"id":id,"status":"Done","expected_revision":2,"commit":{"hash":"123abcd","repository":"team/service"}})).unwrap();
    let search = |input| call(&db, "search_tickets", input).unwrap();
    let day = search(json!({"query":id}))[0]["updated"].as_str().unwrap()[..10].to_owned();
    let filters = json!({"updated_from":day,"updated_to":day,"author":"agent","priority":"High","note_kind":"research","has_commit":true,"has_links":true,"label":"web"});
    assert_eq!(search(filters.clone())[0]["id"], id);
    for (field, v) in [
        ("priority", json!("Low")),
        ("author", json!("human")),
        ("open_only", json!(true)),
        ("note_kind", json!("work")),
    ] {
        let mut changed = filters.clone();
        changed[field] = v;
        assert_eq!(search(changed), json!([]));
    }
    assert_eq!(search(json!({"updated_to":"2000-01-01"})), json!([]));
    assert_eq!(
        search(json!({"open_only":true})).as_array().unwrap().len(),
        2
    );
    assert_eq!(search(json!({"sort":"priority"}))[0]["id"], "DKT-3");
    assert_eq!(
        search(json!({"sort":"priority","offset":1,"limit":1}))[0]["id"],
        id
    );
    assert_eq!(search(json!({"sort":"title"}))[0]["id"], id);
    assert_eq!(
        search(json!({"sort":"title","direction":"desc"}))[0]["id"],
        "DKT-1"
    );
    assert_eq!(search(json!({"sort":"revision"}))[0]["id"], id);
    assert_eq!(
        db.run(Operation::ListLabels, "human").unwrap(),
        json!(["Web"])
    );
    for sort in [
        "relevance",
        "title",
        "status",
        "priority",
        "created",
        "updated",
        "revision",
        "id",
        "project",
    ] {
        assert_eq!(
            search(json!({"sort":sort,"direction":"asc"}))
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }
    for bad in [
        json!({"updated_from":"2026-02-30"}),
        json!({"sort":"oops"}),
        json!({"priority":"Fast"}),
        json!({"updated_from":"2026-01-02","updated_to":"2026-01-01"}),
    ] {
        assert!(call(&db, "search_tickets", bad).is_err());
    }
}

#[test]
fn target_versions_preserve_retries_sort_filter_clear_and_restore() {
    let db = empty();
    add_project(&db);
    for version in [
        None,
        Some("v0.10.0"),
        Some("0.9.0"),
        Some("1.0.0"),
        Some("1.0.0-rc.1"),
    ] {
        let create = json!({"project":"DKT","title":"Fix","target_version":version,"request_id":version.unwrap_or("old")});
        let first = call(&db, "create_ticket", create.clone()).unwrap();
        assert_eq!(call(&db, "create_ticket", create).unwrap(), first);
    }
    let versions = json!(["0.9.0", "0.10.0", "1.0.0-rc.1", "1.0.0"]);
    assert_eq!(
        db.run(Operation::ListTargetVersions, "human").unwrap(),
        versions
    );
    let search = |input| call(&db, "search_tickets", input).unwrap();
    let hits = search(json!({"sort":"target_version"}));
    for i in 0..4 {
        assert_eq!(hits[i]["target_version"], versions[i]);
    }
    assert_eq!(hits[4]["id"], "DKT-1");
    assert_eq!(
        search(json!({"sort":"target_version","direction":"desc","limit":1,"offset":1}))[0]["id"],
        "DKT-5"
    );
    assert_eq!(
        search(json!({"target_version":""}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        search(json!({"target_version":"v0.10.0","query":"fix","project":"DKT"}))[0]["id"],
        "DKT-2"
    );
    assert_eq!(
        search(json!({"target_version":"0.9.0","query":"DKT-2"})),
        json!([])
    );
    let id = "DKT-2";
    for invalid in ["v", "1.3", "01.0.0", "1.2.3-"] {
        assert!(call(
            &db,
            "update_ticket",
            json!({"id":id,"target_version":invalid,"expected_revision":1})
        )
        .is_err());
    }
    call(
        &db,
        "update_ticket",
        json!({"id":id,"title":"Revised","expected_revision":1}),
    )
    .unwrap();
    let read =
        || call(&db, "get_ticket", json!({"id":id})).unwrap()["ticket"]["target_version"].clone();
    assert_eq!(read(), "0.10.0");
    call(
        &db,
        "update_ticket",
        json!({"id":id,"target_version":"v1.0.0","expected_revision":2}),
    )
    .unwrap();
    assert_eq!(read(), "1.0.0");
    assert!(call(
        &db,
        "update_ticket",
        json!({"id":id,"target_version":"","expected_revision":2})
    )
    .is_err());
    call(
        &db,
        "update_ticket",
        json!({"id":id,"target_version":"","expected_revision":3}),
    )
    .unwrap();
    assert!(read().is_null());
    let archive = db.export().unwrap();
    assert_eq!(archive.version, 4);
    let dest = empty();
    dest.restore(archive.clone()).unwrap();
    assert_eq!(json!(dest.export().unwrap()), json!(archive));
}

#[test]
fn restore_pre_version_archive_and_replay_create() {
    let db = empty();
    add_project(&db);
    let input = json!({"title":"Existing","project":"DKT","request_id":"legacy"});
    let first = call(&db, "create_ticket", input.clone()).unwrap();
    let mut archive = json!(db.export().unwrap());
    archive["version"] = json!(2);
    archive["tickets"][0]
        .as_object_mut()
        .unwrap()
        .remove("target_version");
    assert!(!archive["requests"][0][1]
        .as_str()
        .unwrap()
        .contains("target_version"));
    let dest = empty();
    dest.restore(serde_json::from_value(archive).unwrap())
        .unwrap();
    assert_eq!(call(&dest, "create_ticket", input).unwrap(), first);
    assert!(dest.export().unwrap().tickets[0].target_version.is_none());
}

#[test]
fn closing_commit_survives_activity_paging_but_not_reopening() {
    let db = empty();
    add_project(&db);
    let id = "DKT-1";
    let commit = json!({"repository":"team/export","branch":"fix/retry","hash":"abc1234"});
    call(
        &db,
        "create_ticket",
        json!({"project":"DKT","title":"Export"}),
    )
    .unwrap();
    call(
        &db,
        "update_ticket",
        json!({"id":id,"expected_revision":1,"status":"Done","commit":commit}),
    )
    .unwrap();
    for _ in 0..20 {
        call(&db, "add_note", json!({"id":id,"text":"Verified"})).unwrap();
    }
    let detail = call(&db, "get_ticket", json!({"id":id})).unwrap();
    assert_eq!(detail["closing_commit"], commit);
    assert!(detail["notes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n["commit"].is_null()));
    for (rev, status) in [(22, "In progress"), (23, "Done")] {
        call(
            &db,
            "update_ticket",
            json!({"id":id,"expected_revision":rev,"status":status}),
        )
        .unwrap();
        assert!(call(&db, "get_ticket", json!({"id":id})).unwrap()["closing_commit"].is_null());
    }
    let history = call(
        &db,
        "get_ticket",
        json!({"id":id,"before":detail["next_before"]}),
    )
    .unwrap();
    assert_eq!(history["notes"][0]["commit"], commit);
}

fn link_pair(db: &Store) {
    add_project(db);
    call(db, "add_project", json!({"prefix":"API","name":"Services"})).unwrap();
    for project in ["DKT", "API"] {
        call(
            db,
            "create_ticket",
            json!({"project":project,"title":project}),
        )
        .unwrap();
    }
}

#[test]
fn links_are_reciprocal_idempotent_and_removable_from_either_side() {
    for (relation, inverse) in [
        ("related_to", "related_to"),
        ("blocks", "blocked_by"),
        ("blocked_by", "blocks"),
        ("documents", "documented_by"),
        ("documented_by", "documents"),
        ("depends_on", "required_by"),
        ("required_by", "depends_on"),
    ] {
        let db = empty();
        link_pair(&db);
        let link =
            json!({"id":"dkt-1","target_id":"api-1","relation":relation,"expected_revision":1});
        let reverse =
            json!({"id":"API-1","target_id":"DKT-1","relation":inverse,"expected_revision":2});
        let result = call(&db, "link_tickets", link.clone()).unwrap();
        assert_eq!(result["changed"], true);
        assert_eq!(result["revision"], 2);
        assert_eq!(result["target_revision"], 2);
        assert!(call(&db, "unlink_tickets", link).is_err());
        assert_eq!(
            call(&db, "link_tickets", reverse.clone()).unwrap()["changed"],
            false
        );
        for (source, target, kind) in [("DKT-1", "API-1", relation), ("API-1", "DKT-1", inverse)] {
            let d = call(&db, "get_ticket", json!({"id":source})).unwrap();
            assert_eq!(d["ticket"]["revision"], 2);
            assert_eq!(
                d["links"],
                json!([{"id":target,"relation":kind,"title":&target[..3],"status":"Backlog"}])
            );
            assert_eq!(d["notes"][0]["kind"], "link");
            assert!(d["notes"][0]["text"]
                .as_str()
                .unwrap()
                .contains(&kind.replace('_', " ")));
        }
        assert_eq!(db.export().unwrap().links.len(), 1);
        let result = call(&db, "unlink_tickets", reverse).unwrap();
        assert_eq!(result["target_revision"], 3);
        for id in ["DKT-1", "API-1"] {
            let d = call(&db, "get_ticket", json!({"id":id})).unwrap();
            assert_eq!(d["links"], json!([]));
            assert_eq!(d["ticket"]["revision"], 3);
            assert_eq!(d["notes"].as_array().unwrap().len(), 2);
        }
    }
}

#[test]
fn link_validation_and_live_details() {
    let db = empty();
    link_pair(&db);
    for (target, kind) in [
        ("dkt-1", "blocks"),
        ("DKT-42", "blocks"),
        ("API-1", "unknown"),
    ] {
        let link = json!({"id":"DKT-1","expected_revision":1,"target_id":target,"relation":kind});
        assert!(call(&db, "link_tickets", link).is_err());
    }
    assert!(db.export().unwrap().notes.is_empty());
    for (revision, kind) in [(1, "documents"), (2, "depends_on")] {
        call(
            &db,
            "link_tickets",
            json!({"id":"DKT-1","expected_revision":revision,"target_id":"API-1","relation":kind}),
        )
        .unwrap();
    }
    call(
        &db,
        "update_ticket",
        json!({"id":"API-1","expected_revision":3,"title":"New title","status":"Done"}),
    )
    .unwrap();
    let d = call(&db, "get_ticket", json!({"id":"DKT-1"})).unwrap();
    assert_eq!(d["links"].as_array().unwrap().len(), 2);
    assert_eq!(d["links"][0]["status"], "Done");
    assert_eq!(d["links"][0]["title"], "New title");
    let unlink =
        json!({"id":"DKT-1","expected_revision":3,"target_id":"API-1","relation":"documents"});
    call(&db, "unlink_tickets", unlink).unwrap();
    let d = call(&db, "get_ticket", json!({"id":"DKT-1"})).unwrap();
    assert_eq!(d["links"].as_array().unwrap().len(), 1);
    assert_eq!(d["links"][0]["relation"], "depends_on");
    assert_eq!(
        call(&db, "search_tickets", json!({"note_kind":"link"}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        call(&db, "search_tickets", json!({"has_links":true})).unwrap(),
        json!([])
    );
}

#[test]
fn links_survive_reopen_and_archive_roundtrip() {
    let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let db = Store::open(&file, |_| {}).unwrap();
    link_pair(&db);
    let mut legacy = json!(db.export().unwrap());
    legacy["version"] = json!(3);
    legacy.as_object_mut().unwrap().remove("links");
    let restored = empty();
    restored
        .restore(serde_json::from_value(legacy).unwrap())
        .unwrap();
    assert!(restored.export().unwrap().links.is_empty());
    call(
        &db,
        "link_tickets",
        json!({"id":"DKT-1","expected_revision":1,"target_id":"API-1","relation":"blocked_by"}),
    )
    .unwrap();
    drop(db);
    let db = Store::open(&file, |_| {}).unwrap();
    let a = db.export().unwrap();
    assert_eq!(a.links.len(), 1);
    let restored = empty();
    let mut invalid = a.clone();
    invalid.links[0].target_id = "API-999".into();
    assert!(restored.restore(invalid).is_err());
    assert!(restored.export().unwrap().projects.is_empty());
    restored
        .restore(serde_json::from_value(json!(a)).unwrap())
        .unwrap();
    assert_eq!(json!(restored.export().unwrap()), json!(a));
    assert_eq!(
        call(&restored, "get_ticket", json!({"id":"API-1"})).unwrap()["links"][0]["relation"],
        "blocks"
    );
    drop(db);
    std::fs::remove_file(file).unwrap();
}
