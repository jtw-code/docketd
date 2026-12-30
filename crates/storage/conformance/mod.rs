use super::provider;
use docketed_core::{model::Operation, Caller};
use docketed_storage::Service as Store;
fn open(path: &Path) -> Store {
    Store::new(provider(path), |_| {})
}
use serde_json::{json, Value};
use std::path::Path;
fn call(db: &Store, op: &str, input: Value) -> anyhow::Result<Value> {
    let operation: Operation = serde_json::from_value(json!({"op":op,"input":input}))?;
    db.run(operation, Caller::Agent)
}
fn empty() -> Store {
    open(Path::new(":memory:"))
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
        Operation::Review(docketed_core::model::Review {
            commit: None,
            id: "DKT-2".into(),
            text: "Verified".into(),
            expected_revision: 2,
        }),
        Caller::Human,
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
    let db = open(&file);
    add_project(&db);
    let first = call(&db, "create_ticket", create.clone()).unwrap();
    let receipt = call(&db, "add_note", note.clone()).unwrap();
    drop(db);
    let db = open(&file);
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
    assert_eq!(
        db.run(Operation::ListProjects, Caller::Agent).unwrap(),
        json!([])
    );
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
        db.run(Operation::ListLabels, Caller::Human).unwrap(),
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
        db.run(Operation::ListTargetVersions, Caller::Human)
            .unwrap(),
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
    assert_eq!(archive.version, 11);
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
fn pull_request_survives_closure_and_restore_and_can_be_retargeted() -> anyhow::Result<()> {
    let db = empty();
    add_project(&db);
    let url = "https://github.com/team/app/pull/42";
    let create = json!({"project":"DKT", "title":"Export", "pull_request_url":url,
        "target_branch":"main", "request_id":"export-retry"});
    let receipt = call(&db, "create_ticket", create.clone())?;
    let commit = json!({"repository":"person/fork","branch":"fix/retry","hash":"abc1234"});
    call(
        &db,
        "update_ticket",
        json!({"id":"DKT-1","expected_revision":1,"status":"Done","commit":commit}),
    )?;
    let archive = db.export()?;
    let mut old = archive.clone();
    old.version = 10;
    assert!(empty().restore(old).is_err());
    let dest = empty();
    dest.restore(archive)?;
    assert_eq!(call(&dest, "create_ticket", create)?, receipt);
    let read = || call(&dest, "get_ticket", json!({"id":"DKT-1"})).unwrap();
    let patch = |rev, mut input: Value| {
        input["id"] = json!("DKT-1");
        input["expected_revision"] = json!(rev);
        call(&dest, "update_ticket", input)
    };
    assert_eq!(read()["ticket"]["pull_request_url"], url);
    assert_eq!(read()["ticket"]["target_branch"], "main");
    assert!(patch(1, json!({"target_branch":"stale"})).is_err());
    patch(2, json!({"target_branch":"release/1.0"}))?;
    assert_eq!(read()["ticket"]["target_branch"], "release/1.0");
    patch(
        3,
        json!({"pull_request_url":"https://git.example/team/app/pulls/99"}),
    )?;
    assert!(read()["ticket"]["target_branch"].is_null());
    patch(4, json!({"pull_request_url":url, "target_branch":"main"}))?;
    patch(5, json!({"pull_request_url":""}))?;
    assert!(read()["ticket"]["pull_request_url"].is_null());
    assert!(read()["ticket"]["target_branch"].is_null());
    assert_eq!(read()["closing_commit"], commit);
    for value in [
        "javascript:alert(1)",
        "http://host/pr",
        "https://name:pass@host/pr",
        "https://host/pr?token=x",
        "https://host/pr#section",
        "https://host/pr 1",
    ] {
        assert!(patch(6, json!({"pull_request_url":value})).is_err());
    }
    assert!(patch(6, json!({"target_branch":"orphan"})).is_err());
    assert_eq!(read()["ticket"]["revision"], 6);
    Ok(())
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
    let db = open(&file);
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
    let db = open(&file);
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

#[test]
fn concurrent_writers_share_counters_receipts_and_revisions() {
    use std::sync::{Arc, Barrier};
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let db = open(&path);
    add_project(&db);
    let input = json!({"title":"Retried","project":"DKT","request_id":"common"});
    let barrier = Arc::new(Barrier::new(6));
    let writers:Vec<_>=(0..6).map(|i|{
        let connection=open(&path);
        let start=barrier.clone();
        let input=input.clone();
        std::thread::spawn(move || {
            start.wait();
            let receipt=call(&connection,"create_ticket",input).unwrap();
            let mine=call(&connection,"create_ticket",json!({"title":format!("Task {i}"),"project":"DKT"})).unwrap();
            let result=call(&connection,"update_ticket",json!({"id":receipt["id"],"title":format!("Winner {i}"),"expected_revision":1,"status":"In review"}));
            if let Err(error)=&result {
                assert_eq!(docketed_storage::fault(error)["current_revision"],2);
            }
            (receipt,mine["id"].as_str().unwrap().to_owned(),result.is_ok())
        })
    }).collect();
    let outcomes: Vec<_> = writers.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(outcomes.iter().filter(|o| o.2).count(), 1);
    assert!(outcomes.iter().all(|o| o.0 == outcomes[0].0));
    assert_eq!(
        outcomes
            .iter()
            .map(|o| &o.1)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        6
    );
    drop(db);
    let db = open(&path);
    assert_eq!(call(&db, "create_ticket", input).unwrap(), outcomes[0].0);
    let backup = db.export().unwrap();
    assert_eq!(backup.tickets.len(), 7);
    assert_eq!(backup.notes.len(), 1);
    assert_eq!(backup.requests.len(), 1);
    assert_eq!(backup.project_counters["DKT"], 7);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn only_committed_writes_notify_and_review_is_human_only() {
    use std::sync::mpsc::channel;
    let (tx, rx) = channel();
    let db = Store::new(provider(Path::new(":memory:")), move |change| {
        tx.send(change).unwrap()
    });
    add_project(&db);
    assert_eq!(rx.try_recv().unwrap().project.as_deref(), Some("DKT"));
    let input = json!({"title":"Review","project":"DKT","status":"In review","request_id":"x"});
    let first = call(&db, "create_ticket", input.clone()).unwrap();
    let change = rx.try_recv().unwrap();
    assert_eq!(change.reviews, 1);
    assert_eq!(change.tickets[0].id, "DKT-1");
    assert_eq!(change.tickets[0].revision, 1);
    assert_eq!(call(&db, "create_ticket", input).unwrap(), first);
    let invalid = json!({"id":"DKT-1","status":"Done","expected_revision":1,"title":""});
    assert!(call(&db, "update_ticket", invalid).is_err());
    let review = json!({"id":"DKT-1","text":"verified","expected_revision":1});
    assert!(call(&db, "review", review.clone()).is_err());
    assert!(call(
        &db,
        "review",
        json!({"id":"DKT-1","text":"x","expected_revision":1,"author":"human"})
    )
    .is_err());
    assert_eq!(db.reviews().unwrap(), 1);
    assert!(db.export().unwrap().notes.is_empty());
    assert!(rx.try_recv().is_err());
    db.run(
        Operation::Review(serde_json::from_value(review).unwrap()),
        Caller::Human,
    )
    .unwrap();
    let change = rx.try_recv().unwrap();
    assert_eq!(change.reviews, 0);
    assert_eq!(change.caller, Caller::Human);
    assert_eq!(change.tickets[0].revision, 2);
    call(
        &db,
        "create_ticket",
        json!({"project":"DKT","title":"Another"}),
    )
    .unwrap();
    rx.try_recv().unwrap();
    let mut link =
        json!({"id":"DKT-1","expected_revision":2,"target_id":"DKT-2","relation":"blocks"});
    call(&db, "link_tickets", link.clone()).unwrap();
    let pair = rx.try_recv().unwrap().tickets;
    assert_eq!(
        pair.iter()
            .map(|t| (t.id.as_str(), t.revision))
            .collect::<Vec<_>>(),
        [("DKT-1", 3), ("DKT-2", 2)]
    );
    link["expected_revision"] = json!(3);
    call(&db, "link_tickets", link).unwrap();
    let archive = db.export().unwrap();
    assert!(db.restore(archive).is_err());
    assert!(rx.try_recv().is_err());
}

#[test]
fn saved_views_keep_scope_sort_and_relative_dates_across_restarts_and_backups() {
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let db = open(&path);
    add_project(&db);
    call(
        &db,
        "add_project",
        json!({"name":"Elsewhere","prefix":"OUT"}),
    )
    .unwrap();
    for (title, project) in [("Zebra", "DKT"), ("Apple", "DKT"), ("Banana", "OUT")] {
        call(
            &db,
            "create_ticket",
            json!({"title":title,"project":project,"priority":"High"}),
        )
        .unwrap();
    }
    let search = json!({"dql":"updated >= -7d OR project = OUT","project":"DKT","priority":"High","sort":"title","direction":"asc"});
    let expected = call(&db, "search_tickets", search.clone()).unwrap();
    assert_eq!(expected.as_array().unwrap().len(), 2);
    assert_eq!(expected[0]["title"], "Apple");
    let mut input = json!({"name":"Recent","pinned":true,"search":search});
    let first = call(&db, "save_view", input.clone()).unwrap();
    drop(db);
    let db = open(&path);
    let run = json!({"id":first["id"]});
    assert_eq!(call(&db, "run_saved_view", run.clone()).unwrap(), expected);
    assert_eq!(
        call(
            &db,
            "run_saved_view",
            json!({"id":first["id"],"limit":1,"offset":1})
        )
        .unwrap(),
        json!([expected[1]])
    );
    let mut archive = db.export().unwrap();
    assert_eq!(
        archive.saved_views[0].search.dql.as_deref(),
        Some("updated >= -7d OR project = OUT")
    );
    let restored = empty();
    restored.restore(archive.clone()).unwrap();
    assert_eq!(
        call(&restored, "run_saved_view", run.clone()).unwrap(),
        expected
    );
    input["name"] = json!("Copy");
    input["pinned"] = json!(false);
    let copy = call(&db, "save_view", input.clone()).unwrap();
    assert_ne!(copy["id"], first["id"]);
    input["id"] = copy["id"].clone();
    input["expected_revision"] = json!(1);
    input["name"] = json!("Renamed");
    assert_eq!(
        call(&db, "save_view", input.clone()).unwrap()["revision"],
        2
    );
    assert!(call(&db, "save_view", input).is_err());
    call(
        &db,
        "delete_view",
        json!({"id":copy["id"],"expected_revision":2}),
    )
    .unwrap();
    assert_eq!(
        db.run(Operation::ListSavedViews, Caller::Human).unwrap(),
        json!([first])
    );
    let broken = empty();
    archive.saved_views[0].search.dql = Some("obsolete = 1".into());
    broken.restore(archive).unwrap();
    let error = call(&broken, "run_saved_view", run).unwrap_err();
    assert_eq!(docketed_storage::fault(&error)["start"], 0);
    assert_eq!(
        broken.export().unwrap().saved_views[0]
            .search
            .dql
            .as_deref(),
        Some("obsolete = 1")
    );
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn explicit_view_shares_run_as_recipient_survive_restore_and_revoke() {
    use docketed_core::model::Actor;
    let db = empty();
    add_project(&db);
    let person = |name: &str, owner: Option<&Actor>| {
        let value = db.run(serde_json::from_value(json!({
            "op":"save_identity", "input":{"name":name,"active":true,"owner_id":owner.map(|p|&p.id)}
        })).unwrap(),Caller::Human).unwrap();
        let id = value["id"].as_str().unwrap().to_string();
        Actor {
            owner_id: owner.map_or_else(|| id.clone(), |p| p.id.clone()),
            id,
            origin: if owner.is_some() {
                Caller::Agent
            } else {
                Caller::Human
            },
        }
    };
    let alice = person("Alice", None);
    let bob = person("Bob", None);
    let carol = person("Carol", None);
    let bot = person("Codex", Some(&alice));
    let run = |db: &Store, actor: &Actor, op: &str, input: Value| {
        db.run_as(
            serde_json::from_value(json!({"op":op,"input":input})).unwrap(),
            actor,
        )
    };
    for p in [&alice, &bob] {
        run(
            &db,
            p,
            "create_ticket",
            json!({"title":"Mine","project":"DKT","assignee_id":p.id}),
        )
        .unwrap();
    }
    let mut data = json!({"name":"Mine","search":{"project":"DKT","dql":"assignee = currentUser()"},"pinned":true});
    let invalid = [
        json!([alice.id]),
        json!([bot.id]),
        json!(["default"]),
        json!(["missing"]),
        json!([bob.id, bob.id]),
    ];
    for recipients in &invalid {
        data["shared_with"] = recipients.clone();
        assert!(run(&db, &alice, "save_view", data.clone()).is_err());
    }
    data["shared_with"] = json!([bob.id, carol.id]);
    assert!(run(&db, &bot, "save_view", data.clone()).is_err());
    let view = run(&db, &alice, "save_view", data.clone()).unwrap();
    assert_eq!(view["shared"], true);
    let lookup = json!({"id":view["id"]});
    for (actor, id) in [(&alice, "DKT-1"), (&bob, "DKT-2")] {
        let result = run(&db, actor, "run_saved_view", lookup.clone()).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["id"], id);
    }
    let shared = db.run_as(Operation::ListSavedViews, &bob).unwrap();
    assert_eq!(shared[0]["owner"], alice.id);
    assert_eq!(shared[0]["shared_with"], json!([]));
    assert!(!shared.to_string().contains(&carol.id));
    data["id"] = view["id"].clone();
    data["expected_revision"] = json!(1);
    data.as_object_mut().unwrap().remove("shared_with");
    for actor in [&bob, &bot] {
        assert!(run(&db, actor, "save_view", data.clone()).is_err());
        assert!(run(
            &db,
            actor,
            "delete_view",
            json!({"id":view["id"],"expected_revision":1})
        )
        .is_err());
    }
    let legacy_edit = run(&db, &alice, "save_view", data.clone()).unwrap();
    assert_eq!(legacy_edit["shared_with"], view["shared_with"]);
    let backup = db.export().unwrap();
    let restored = empty();
    restored.restore(backup.clone()).unwrap();
    assert_eq!(
        restored.run_as(Operation::ListSavedViews, &bob).unwrap()[0]["id"],
        view["id"]
    );
    assert_eq!(json!(restored.export().unwrap()), json!(backup));
    for recipients in invalid {
        let mut bad = backup.clone();
        bad.saved_views[0].shared_with = serde_json::from_value(recipients).unwrap();
        let fresh = empty();
        assert!(fresh.restore(bad).is_err());
        assert!(fresh.export().unwrap().projects.is_empty());
    }
    let mut legacy = backup;
    legacy.version = 8;
    let old = empty();
    old.restore(legacy).unwrap();
    assert_eq!(
        old.run_as(Operation::ListSavedViews, &bob).unwrap(),
        json!([])
    );
    data["shared_with"] = json!([]);
    assert!(run(&db, &alice, "save_view", data.clone()).is_err());
    assert!(run(&db, &bob, "run_saved_view", lookup.clone()).is_ok());
    data["expected_revision"] = json!(2);
    let private = run(&db, &alice, "save_view", data).unwrap();
    assert_eq!(private["shared"], false);
    assert!(run(&db, &bob, "run_saved_view", lookup.clone()).is_err());
    run(
        &restored,
        &alice,
        "delete_view",
        json!({"id":view["id"],"expected_revision":2}),
    )
    .unwrap();
    assert!(run(&restored, &bob, "run_saved_view", lookup).is_err());
}

#[test]
fn dashboards_keep_only_definitions_and_respect_recipient_permissions() -> anyhow::Result<()> {
    use docketed_core::model::Actor;
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let db = open(&path);
    let run = |db: &Store, actor: &Actor, op: &str, input: Value| {
        db.run_as(
            serde_json::from_value(json!({"op":op,"input":input})).unwrap(),
            actor,
        )
    };
    let person = |name: &str| -> anyhow::Result<Actor> {
        let value = run(
            &db,
            &Caller::Human.into(),
            "save_identity",
            json!({"name":name,"active":true}),
        )?;
        let id = value["id"].as_str().unwrap().to_string();
        Ok(Actor {
            owner_id: id.clone(),
            id,
            origin: Caller::Human,
        })
    };
    let alice = person("Alice")?;
    let bob = person("Bob")?;
    let carol = person("Carol")?;
    let agent = run(
        &db,
        &alice,
        "save_identity",
        json!({"name":"Agent","owner_id":alice.id,"active":true}),
    )?;
    let view = run(
        &db,
        &alice,
        "save_view",
        json!({"name":"Private search","pinned":false,"search":{"dql":"title ~ 'confidential'"}}),
    )?;
    let mut input = json!({
        "name":" Overview ","columns":2,"shared_with":[bob.id,carol.id],
        "widgets":[
            {"title":"Mine","kind":"count","search":{"dql":"assignee = currentUser()"}},
            {"title":"Work","kind":"table","view_id":view["id"]},
            {"title":"Status","kind":"bar","group_by":"status","search":{"open_only":true}},
            {"title":"Active","kind":"pie","group_by":"assignee","search":{"priority":"High"}}
        ]
    });
    for malformed in [
        json!({"columns":0}),
        json!({"columns":3}),
        json!({"name":" "}),
        json!({"widgets":[]}),
        json!({"widgets":vec![input["widgets"][0].clone();25]}),
        json!({"widgets":[{"title":"Missing search","kind":"table"}]}),
        json!({"widgets":[{"title":"Both","kind":"table","search":{},"view_id":view["id"]}]}),
        json!({"widgets":[{"title":"Invalid","kind":"table","search":{"dql":"not a query"}}]}),
        json!({"widgets":[{"title":"No grouping","kind":"pie","search":{}}]}),
        json!({"widgets":[{"title":"Unsupported","kind":"bar","group_by":"week","search":{}}]}),
        json!({"widgets":[{"title":"Missing","kind":"table","view_id":"0".repeat(32)}]}),
        json!({"shared_with":[alice.id]}),
        json!({"shared_with":[bob.id,bob.id]}),
        json!({"shared_with":[agent["id"]]}),
        json!({"shared_with":["unknown"]}),
    ] {
        let mut bad = input.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(malformed.as_object().unwrap().clone());
        assert!(run(&db, &alice, "save_dashboard", bad).is_err());
    }
    let first = run(&db, &alice, "save_dashboard", input.clone())?;
    assert_eq!(first["name"], "Overview");
    assert_eq!(first["revision"], 1);
    assert_eq!(first["shared"], true);
    assert_eq!(first["owner"], alice.id);
    assert_eq!(first["widgets"][1]["view_id"], view["id"]);
    assert!(run(&db, &alice, "save_dashboard", input.clone()).is_err());
    drop(db);
    let db = open(&path);
    assert_eq!(
        db.run_as(Operation::ListDashboards, &alice)?,
        json!([first])
    );
    let received = db.run_as(Operation::ListDashboards, &bob)?;
    assert_eq!(received[0]["shared_with"], json!([]));
    assert!(!received.to_string().contains(&carol.id));
    assert!(!received.to_string().contains("confidential"));
    assert_eq!(db.run_as(Operation::ListSavedViews, &bob)?, json!([]));
    assert!(run(&db, &bob, "run_saved_view", json!({"id":view["id"]})).is_err());
    assert_eq!(db.run(Operation::ListDashboards, Caller::Human)?, json!([]));
    let delete = json!({"id":first["id"],"expected_revision":1});
    input["id"] = first["id"].clone();
    input["expected_revision"] = json!(1);
    input.as_object_mut().unwrap().remove("shared_with");
    assert!(run(&db, &bob, "save_dashboard", input.clone()).is_err());
    assert!(run(&db, &bob, "delete_dashboard", delete.clone()).is_err());
    run(
        &db,
        &alice,
        "delete_view",
        json!({"id":view["id"],"expected_revision":1}),
    )?;
    input["columns"] = json!(1);
    input["widgets"].as_array_mut().unwrap().swap(0, 1);
    let edited = run(&db, &alice, "save_dashboard", input.clone())?;
    assert_eq!(edited["shared_with"], first["shared_with"]);
    assert_eq!(edited["widgets"][0]["kind"], "table");
    assert_eq!(edited["columns"], 1);
    for stale in [
        run(&db, &alice, "delete_dashboard", delete),
        run(&db, &alice, "save_dashboard", input.clone()),
    ] {
        assert_eq!(
            docketed_storage::fault(&stale.unwrap_err())["current_revision"],
            2
        );
    }
    let mut archive = db.export()?;
    assert_eq!(archive.version, 11);
    let dest = empty();
    let mut bad = archive.clone();
    bad.dashboards[0].shared_with = vec![agent["id"].as_str().unwrap().into()];
    assert!(dest.restore(bad).is_err());
    assert!(dest.export()?.dashboards.is_empty());
    let mut bad = archive.clone();
    bad.dashboards[0].widgets[0].view_id = Some("invalid".into());
    assert!(dest.restore(bad).is_err());
    // Missing views and obsolete DQL are recoverable definitions.
    archive.dashboards[0].widgets[1]
        .search
        .as_mut()
        .unwrap()
        .dql = Some("retiredField = now".into());
    dest.restore(serde_json::from_value(json!(archive))?)?;
    assert_eq!(json!(dest.export()?), json!(archive));
    assert_eq!(
        dest.run_as(Operation::ListDashboards, &bob)?[0]["revision"],
        2
    );
    input["expected_revision"] = json!(2);
    input["shared_with"] = json!([]);
    let private = run(&db, &alice, "save_dashboard", input)?;
    assert_eq!(private["shared"], false);
    assert_eq!(db.run_as(Operation::ListDashboards, &bob)?, json!([]));
    run(
        &db,
        &alice,
        "delete_dashboard",
        json!({"id":first["id"],"expected_revision":3}),
    )?;
    assert!(db.export()?.dashboards.is_empty());
    drop(db);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
fn owned_agents_assignment_actor_history_and_personal_searches() {
    use docketed_core::model::Actor;
    let db = empty();
    add_project(&db);
    let local = Actor::from(Caller::Human);
    let run = |actor: &Actor, op: &str, input: Value| -> anyhow::Result<Value> {
        db.run_as(
            serde_json::from_value(json!({"op":op,"input":input}))?,
            actor,
        )
    };
    let register = |name: &str, owner: Option<&Actor>| {
        let saved = run(
            &local,
            "save_identity",
            json!({"name":name,"owner_id":owner.map(|a|&a.id),"active":true}),
        )
        .unwrap();
        let id = saved["id"].as_str().unwrap().to_string();
        Actor {
            owner_id: owner.map_or_else(|| id.clone(), |a| a.id.clone()),
            id,
            origin: if owner.is_some() {
                Caller::Agent
            } else {
                Caller::Human
            },
        }
    };
    let alice = register("Alice", None);
    let bob = register("Bob", None);
    let a = register("Codex", Some(&alice));
    let b = register("Codex", Some(&bob));
    let mut forged = a.clone();
    forged.owner_id = bob.id.clone();
    assert!(db.run_as(Operation::ListUsers, &forged).is_err());
    assert!(run(
        &a,
        "save_identity",
        json!({"name":"Impostor","active":true})
    )
    .is_err());
    let id = "DKT-1";
    for (idx, agent) in [&a, &b].into_iter().enumerate() {
        let input = json!({"title":"Issue","project":"DKT","assignee_id":agent.id,"request_id":"shared-id"});
        let first = run(agent, "create_ticket", input.clone()).unwrap();
        assert_eq!(first["id"], format!("DKT-{}", idx + 1));
        assert_eq!(run(agent, "create_ticket", input).unwrap(), first);
        let query = json!({"dql":"creator IN (myAgents()) AND assignee IN (currentUser(),myAgents()) ORDER BY id"});
        let view = run(
            agent,
            "save_view",
            json!({"name":"Team","search":query,"pinned":true}),
        )
        .unwrap();
        let result = run(agent, "run_saved_view", json!({"id":view["id"]})).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["id"], first["id"]);
        let other = if idx == 0 { &bob } else { &alice };
        assert!(run(other, "run_saved_view", json!({"id":view["id"]})).is_err());
    }
    assert!(run(&b, "add_note", json!({"id":id,"actor":a,"text":"forged"})).is_err());
    run(
        &a,
        "add_note",
        json!({"id":id,"kind":"research","text":"Evidence","urls":["https://example.org"]}),
    )
    .unwrap();
    run(
        &b,
        "add_note",
        json!({"id":id,"kind":"work","text":"Another comment"}),
    )
    .unwrap();
    let filter = json!({"dql":"note.kind = research AND note.author IN (myAgents())"});
    assert_eq!(
        run(&alice, "search_tickets", filter.clone()).unwrap()[0]["id"],
        id
    );
    assert_eq!(run(&bob, "search_tickets", filter).unwrap(), json!([]));
    assert!(run(
        &alice,
        "assign_ticket",
        json!({"id":id,"assignee_id":b.id,"expected_revision":2})
    )
    .is_err());
    assert!(run(
        &alice,
        "assign_ticket",
        json!({"id":id,"assignee_id":"unknown","expected_revision":3})
    )
    .is_err());
    run(
        &alice,
        "assign_ticket",
        json!({"id":id,"assignee_id":b.id,"expected_revision":3}),
    )
    .unwrap();
    let detail = || call(&db, "get_ticket", json!({"id":id})).unwrap();
    assert_eq!(detail()["ticket"]["created_by"], json!(a));
    assert_eq!(detail()["ticket"]["updated_by"], json!(alice));
    assert_eq!(detail()["notes"][0]["previous_assignee_id"], a.id);
    assert_eq!(detail()["notes"][0]["assignee_id"], b.id);
    run(
        &b,
        "update_ticket",
        json!({"id":id,"expected_revision":4,"status":"In review"}),
    )
    .unwrap();
    run(
        &bob,
        "review",
        json!({"id":id,"expected_revision":5,"text":"Verified"}),
    )
    .unwrap();
    assert_eq!(detail()["ticket"]["closed_by"], json!(bob));
    assert_eq!(detail()["ticket"]["reviewed_by"], json!(bob));
    run(
        &alice,
        "update_ticket",
        json!({"id":id,"expected_revision":6,"status":"Backlog"}),
    )
    .unwrap();
    assert!(detail()["ticket"]["closed_by"].is_null());
    assert!(detail()["ticket"]["reviewed_by"].is_null());
    run(
        &local,
        "save_identity",
        json!({"id":bob.id,"name":"Robert","active":false,"expected_revision":1}),
    )
    .unwrap();
    assert!(run(&b, "get_ticket", json!({"id":id})).is_err());
    assert_eq!(detail()["ticket"]["assignee_id"], b.id);
    run(
        &alice,
        "unassign_ticket",
        json!({"id":id,"expected_revision":7}),
    )
    .unwrap();
    assert!(run(
        &alice,
        "assign_ticket",
        json!({"id":id,"assignee_id":b.id,"expected_revision":8})
    )
    .is_err());
    assert_eq!(
        call(
            &db,
            "search_tickets",
            json!({"assignee_id":"","creator_id":a.id,"contributor_id":bob.id})
        )
        .unwrap()[0]["id"],
        id
    );
    let archive = db.export().unwrap();
    let recovered = empty();
    recovered.restore(archive.clone()).unwrap();
    assert_eq!(json!(recovered.export().unwrap()), json!(archive));
    let after = call(&recovered, "get_ticket", json!({"id":id})).unwrap();
    assert_eq!(after, detail());
    assert!(after["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["kind"] == "review" && n["actor"] == json!(bob)));
    let mut corrupted = archive;
    corrupted.activity[0].actor.owner_id = "unknown".to_owned();
    assert!(empty().restore(corrupted).is_err());
}
