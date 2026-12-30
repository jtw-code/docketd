use chrono::{DateTime, Utc};
use docketed_query::{parse, parse_at, Expr, Field, Op, Order, Predicate, Query, Value};

fn predicate(query: Query) -> Predicate {
    let Some(Expr::Predicate(p)) = query.filter else {
        panic!("expected a single predicate")
    };
    p
}

fn simple(input: &str) -> Predicate {
    predicate(parse(input).unwrap())
}

#[test]
fn precedence_and_parentheses() {
    let a = Expr::Predicate(simple("status = Done"));
    let b = Expr::Predicate(simple("project = app"));
    let c = Expr::Predicate(simple("label = bug"));
    let d = Expr::Predicate(simple("priority > normal"));
    assert_eq!(
        parse("status=Done or project=app AND not label=bug and priority>normal")
            .unwrap()
            .filter,
        Some(Expr::Or(vec![
            a.clone(),
            Expr::And(vec![b.clone(), Expr::Not(Box::new(c.clone())), d])
        ]))
    );
    assert_eq!(
        parse("NOT (status=Done oR project=app) and label=bug")
            .unwrap()
            .filter,
        Some(Expr::And(vec![
            Expr::Not(Box::new(Expr::Or(vec![a, b]))),
            c
        ]))
    );
}

#[test]
fn typed_literals_and_predicates() {
    assert_eq!(
        simple("Status nOt IN (done, 'IN PROGRESS', \"In review\")"),
        Predicate {
            field: Field::Status,
            op: Op::NotIn,
            values: vec!["Done", "In progress", "In review"]
                .into_iter()
                .map(|s| Value::Text(s.into()))
                .collect(),
        }
    );
    assert_eq!(simple("revision>=42").values, [Value::Integer(42)]);
    for (source, field, expected) in [
        ("id = dckt-7", Field::Id, "DCKT-7"),
        ("project = dckt", Field::Project, "DCKT"),
        ("priority > normal", Field::Priority, "Normal"),
        (
            "target_version < v1.2.0-rc.1+linux",
            Field::TargetVersion,
            "1.2.0-rc.1+linux",
        ),
        ("labels = Feature", Field::Label, "Feature"),
        ("note.kind = LINK", Field::NoteKind, "link"),
        ("note.kind = Assignment", Field::NoteKind, "assignment"),
        ("note.author = Human", Field::NoteAuthor, "human"),
        ("note.text ~ test", Field::NoteText, "test"),
        (
            "note.url !~ 'https://example.org'",
            Field::NoteUrl,
            "https://example.org",
        ),
        ("text ~ 'a test'", Field::Text, "a test"),
        ("description != warning", Field::Description, "warning"),
    ] {
        let p = simple(source);
        assert_eq!(p.field, field);
        assert_eq!(p.values, [Value::Text(expected.into())]);
    }
    assert_eq!(
        simple("commit is NOT empty"),
        Predicate {
            field: Field::Commit,
            op: Op::IsNotEmpty,
            values: vec![]
        }
    );
    assert_eq!(simple("label is empty").op, Op::IsEmpty);
    assert_eq!(simple("label in (a,b)").op, Op::In);
    assert_eq!(simple("title !~ id").op, Op::NotContains);
    for (s, op) in [
        ("=", Op::Eq),
        ("!=", Op::Ne),
        ("<", Op::Lt),
        ("<=", Op::Le),
        (">", Op::Gt),
        (">=", Op::Ge),
    ] {
        assert_eq!(simple(&format!("revision{s}7")).op, op);
    }
}

#[test]
fn quoting_keeps_text_in_a_single_value() {
    let p = simple(r#"title ~ "say \"hi\" \\ 🚧, (x) AND label = a""#);
    assert_eq!(
        p.values,
        [Value::Text(r#"say "hi" \ 🚧, (x) AND label = a"#.into())]
    );
    let p = simple(r"title = 'it\'s fine; DROP TABLE tickets'");
    assert_eq!(
        p.values,
        [Value::Text("it's fine; DROP TABLE tickets".into())]
    );
    assert_eq!(simple("label IN ('and', 'or', ')', ',')").values.len(), 4);
}

#[test]
fn ordering_is_typed_and_optional() {
    let query = parse("ORDER BY priority dEsC, project, target_version ASC").unwrap();
    assert_eq!(query.filter, None);
    assert_eq!(
        query.order_by,
        [
            Order {
                field: Field::Priority,
                descending: true
            },
            Order {
                field: Field::Project,
                descending: false
            },
            Order {
                field: Field::TargetVersion,
                descending: false
            },
        ]
    );
    assert!(parse("status = Blocked ORDER BY updated")
        .unwrap()
        .filter
        .is_some());
}

#[test]
fn errors_pinpoint_utf8_ranges_including_end_of_input() {
    for (source, bad) in [
        ("title ~ '🚧' AND mystery > 1", "mystery"),
        ("status > normal", ">"),
        ("priority = 'Ultra High'", "'Ultra High'"),
        ("status in (done, missing)", "missing"),
        ("title ~ 'unterminated", "'unterminated"),
        (r"title = '\😃'", r"\😃"),
        ("project = DCKT; SELECT", ";"),
        ("title = 'hello\0'", "\0"),
        ("revision != ?", "?"),
        ("ORDER BY title, TITLE", "TITLE"),
        ("(label = 'é'", ""),
        ("created>= ", ""),
        ("", ""),
    ] {
        let error = parse(source).unwrap_err();
        assert_eq!(error.start, source.rfind(bad).unwrap(), "{source}: {error}");
        assert_eq!(&source[error.start..error.end], bad);
        assert!(!error.message.is_empty());
    }
}

#[test]
fn invalid_syntax_types_and_sort_keys_are_rejected() {
    for source in [
        "project = APP1",
        "id = APP-01",
        "id = APP-0",
        "id = APP-",
        "status ~ done",
        "priority = P1",
        "revision < 1.5",
        "revision = -1",
        "revision = now()",
        "target_version = 1.0",
        "target_version = v1.0.0-01",
        "target_version ~ alpha",
        "label > bug",
        "note.kind = issue",
        "note.author = user",
        "commit = abc",
        "text = hello",
        "text IS EMPTY",
        "status is null",
        "status in ()",
        "status in (done,)",
        "status not (done)",
        "label IN (a b)",
        "description = ''",
        "title = '  '",
        "title '=' foo",
        "id=app-1) OR (status=done",
        "project=a AND OR project=b",
        "project=a UNION SELECT *",
        "ORDER BY note.created",
        "ORDER BY label",
        "ORDER BY status ASC DESC",
        "ORDER BY project,",
        "ORDER BY lower(status)",
        "ORDER BY updated LIMIT 1",
    ] {
        assert!(parse(source).is_err(), "unexpectedly accepted {source}");
    }
}

#[test]
fn input_and_complexity_are_bounded() {
    let nest = |n| format!("{}label=x{}", "(".repeat(n), ")".repeat(n));
    let predicates = |n| vec!["label=x"; n].join(" or ");
    let list = |n| format!("label in ({})", vec!["x"; n].join(","));
    let search = |n| format!("title ~ '{}'", "é".repeat(n));
    for (ok, over) in [
        (nest(12), nest(13)),
        (
            format!("{}label=x", "not ".repeat(12)),
            format!("{}label=x", "not ".repeat(13)),
        ),
        (predicates(32), predicates(33)),
        (list(50), list(51)),
        (search(256), search(257)),
        (
            "ORDER BY id,title,updated,status,priority".into(),
            "ORDER BY id,title,updated,status,priority,revision".into(),
        ),
        (
            format!("title={}", "t".repeat(4090)),
            format!("title={}", "t".repeat(4091)),
        ),
    ] {
        parse(&ok).unwrap();
        assert!(parse(&over).is_err());
    }
    assert!(parse(&"(".repeat(257))
        .unwrap_err()
        .message
        .contains("tokens"));
}

fn timestamp(value: &str) -> Value {
    Value::Timestamp(value.into())
}

fn dates(source: &str, clock: &str) -> Vec<Value> {
    let now = clock.parse::<DateTime<Utc>>().unwrap();
    predicate(parse_at(source, now).unwrap()).values
}

#[test]
fn relative_dates_share_one_instant_across_a_leap_day() {
    let clock = "2024-03-01T00:00:00.987654Z";
    assert_eq!(
        dates("updated IN (now(), -24h, -7d, '-4w', +1d, NOW())", clock),
        [
            timestamp("2024-03-01T00:00:00.987Z"),
            timestamp("2024-02-29T00:00:00.987Z"),
            timestamp("2024-02-23T00:00:00.987Z"),
            timestamp("2024-02-02T00:00:00.987Z"),
            timestamp("2024-03-02T00:00:00.987Z"),
            timestamp("2024-03-01T00:00:00.987Z"),
        ]
    );
}

#[test]
fn monday_and_month_boundaries_are_at_utc_midnight() {
    let source = "note.created in (startOfWeek(), startOfMonth())";
    for (clock, monday, first) in [
        ("2024-03-31T23:59:59.999Z", "2024-03-25", "2024-03-01"),
        ("2024-04-01T00:00:00.000Z", "2024-04-01", "2024-04-01"),
        ("2025-01-01T00:00:00.001Z", "2024-12-30", "2025-01-01"),
    ] {
        assert_eq!(
            dates(source, clock),
            [
                timestamp(&format!("{monday}T00:00:00.000Z")),
                timestamp(&format!("{first}T00:00:00.000Z")),
            ]
        );
    }
}

#[test]
fn absolute_dates_and_offsets_are_canonical_utc() {
    assert_eq!(
        simple("created in (2024-02-29, 2024-03-01T01:23:45+02:00)").values,
        [
            timestamp("2024-02-29T00:00:00.000Z"),
            timestamp("2024-02-29T23:23:45.000Z"),
        ]
    );
}

#[test]
fn malformed_and_out_of_range_dates_fail_without_overflow() {
    for invalid in [
        "2023-02-29",
        "2024-03-01T00:00:00",
        "0000-01-01",
        "9999-12-31T23:00:00-10:00",
        "yesterday()",
        "now(5)",
        "now",
        "startOfMonth(1)",
        "1d",
        "-7m",
        "-d",
        "-💡",
        "-9223372036854775808w",
        "+9223372036854775807h",
        "-99999999d",
    ] {
        assert!(parse(&format!("created = {invalid}")).is_err(), "{invalid}");
    }
}
