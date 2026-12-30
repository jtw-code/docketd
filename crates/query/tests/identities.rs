use docketed_core::model::Identity;
use docketed_query::{parse_for, Expr, Field, Op, Predicate, Value};

fn directory() -> Vec<Identity> {
    [
        ("h1", "Ava Lee", None, true),
        ("h2", "Ben", None, true),
        ("h3", "No agents", None, true),
        ("h4", "Former", None, false),
        ("a1", "Codex", Some("h1"), true),
        ("a2", "Editor", Some("h1"), true),
        ("a3", "CoDeX", Some("h2"), true),
        ("a4", "Archived", Some("h1"), false),
        ("a5", "Hidden", Some("h4"), true),
        ("a6", "h1", Some("h1"), false),
    ]
    .into_iter()
    .map(|(id, name, owner_id, active)| Identity {
        id: id.into(),
        name: name.into(),
        owner_id: owner_id.map(String::from),
        instance: None,
        active,
        revision: 1,
    })
    .collect()
}

fn check(input: &str, field: Field, op: Op, ids: &[&str]) {
    let query = parse_for(input, "h1", &directory()).unwrap();
    assert_eq!(
        query.filter,
        Some(Expr::Predicate(Predicate {
            field,
            op,
            values: ids.iter().map(|id| Value::Text((*id).into())).collect()
        }))
    );
}

#[test]
fn literal_ids_beat_display_names_and_can_find_historical_principals() {
    check("creator = h1", Field::Creator, Op::Eq, &["h1"]);
    check("assignee != 'ava lee'", Field::Assignee, Op::Ne, &["h1"]);
    check(
        "contributor IN (Archived, Former)",
        Field::Contributor,
        Op::In,
        &["a4", "h4"],
    );
    check(
        "note.author in (human, AGENT, h1, editor)",
        Field::NoteAuthor,
        Op::In,
        &["human", "agent", "h1", "a2"],
    );
    check("creator is not empty", Field::Creator, Op::IsNotEmpty, &[]);
    check("assignee is empty", Field::Assignee, Op::IsEmpty, &[]);
}

#[test]
fn owner_functions_expand_active_agents_and_preserve_empty_sets() {
    check("assignee = currentUSER()", Field::Assignee, Op::Eq, &["h1"]);
    check(
        "contributor = myAgents()",
        Field::Contributor,
        Op::In,
        &["a1", "a2"],
    );
    check(
        "creator != agentsOf('Ben')",
        Field::Creator,
        Op::NotIn,
        &["a3"],
    );
    check(
        "note.author = agentsOf(h2)",
        Field::NoteAuthor,
        Op::In,
        &["a3"],
    );
    check(
        "assignee = agentsOf('No agents')",
        Field::Assignee,
        Op::In,
        &[],
    );
    check(
        "assignee != agentsOf('Former')",
        Field::Assignee,
        Op::NotIn,
        &[],
    );
    check(
        "contributor NOT IN (currentUser(), myAgents(), agentsOf('Ava Lee'), a1)",
        Field::Contributor,
        Op::NotIn,
        &["h1", "a1", "a2"],
    );
}

#[test]
fn invalid_identity_references_and_operator_errors_have_source_ranges() {
    for (query, token) in [
        ("creator = codex", "codex"),
        ("note.author = 'Missing Name'", "'Missing Name'"),
        ("assignee = agentsOf('Editor')", "'Editor'"),
        ("creator = agentsOf()", ")"),
        ("contributor = myAgents(a2)", "a2"),
        ("assignee = now()", "now"),
        ("assignee > h2", ">"),
        ("note.author ~ h1", "~"),
        ("ORDER BY creator", "creator"),
    ] {
        let err = parse_for(query, "h1", &directory()).unwrap_err();
        assert_eq!(&query[err.start..err.end], token, "{query}: {err}");
    }
    for id in ["a1", "h4", "absent"] {
        assert!(parse_for("creator = currentUser()", id, &directory()).is_err());
        assert!(parse_for("creator = myAgents()", id, &directory()).is_err());
    }
}

#[test]
fn expanded_groups_have_a_query_wide_budget() {
    let mut people = directory();
    for i in 0..2100 {
        people.push(Identity {
            id: format!("worker-{i}"),
            name: "Bot".into(),
            owner_id: Some("h1".into()),
            instance: Some(i.to_string()),
            active: true,
            revision: 1,
        });
    }
    let err = parse_for(
        "creator = myAgents() or contributor = myAgents()",
        "h1",
        &people,
    )
    .unwrap_err();
    assert!(err.message.contains("4096"));
}
