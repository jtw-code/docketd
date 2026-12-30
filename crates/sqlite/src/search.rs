#[path = "aggregate.rs"]
mod grouping;
pub(super) mod ranking;
pub(super) mod tokenizer;

use crate::dql;
use anyhow::{bail, ensure, Result};
use docketed_core::{
    model::{Aggregate, Bucket, Direction, GroupBy, Hit, Search, Sort},
    priority, status, target_version,
};
use docketed_query::Query;
use rusqlite::{Connection, ErrorCode, Row, ToSql};
use std::time::{Duration, Instant};

// Quoted input is an exact phrase. Unquoted terms match word starts first,
// then interior fragments. FTS operators are never taken from untrusted text.
struct Term<'a> {
    text: &'a str,
    prefix: bool,
    fragment: bool,
}
fn terms(q: &str) -> Vec<Term<'_>> {
    let mut result = Vec::new();
    for (i, part) in q.split('"').enumerate() {
        if i % 2 == 1 {
            if !part.trim().is_empty() {
                result.push(Term {
                    text: part,
                    prefix: false,
                    fragment: false,
                });
            }
        } else {
            for token in part.split_whitespace() {
                let text = token.trim_end_matches('*');
                if !text.is_empty() {
                    result.push(Term {
                        text,
                        prefix: true,
                        fragment: text.chars().count() >= 3 && text == token,
                    });
                }
            }
        }
    }
    result
}
pub(super) fn search_terms(q: &str, any: bool) -> (String, String, Option<String>) {
    let mut words = Vec::new();
    let mut fragments = Vec::new();
    let mut required = Vec::new();
    for term in terms(q) {
        let phrase = format!("\"{}\"", term.text);
        let word = if term.prefix {
            format!("{phrase}*")
        } else {
            phrase.clone()
        };
        words.push(word.clone());
        if term.fragment {
            fragments.push(phrase)
        } else {
            required.push(word)
        }
    }
    let join = |terms: Vec<String>| {
        if terms.is_empty() {
            "\"\"".into()
        } else {
            terms.join(if any { " OR " } else { " AND " })
        }
    };
    (
        join(words),
        join(fragments),
        (!any && !required.is_empty()).then(|| join(required)),
    )
}

pub(super) fn ordering(sort: Option<Sort>, direction: Option<Direction>) -> String {
    let sort = sort.unwrap_or(Sort::Relevance);
    let dir = match direction {
        Some(Direction::Asc) => "ASC",
        Some(Direction::Desc) => "DESC",
        None => match sort {
            Sort::Updated | Sort::Created | Sort::Priority | Sort::Revision => "DESC",
            _ => "ASC",
        },
    };
    // Only these constants enter the SQL template. Every user value is bound.
    let column=match sort{
        Sort::Relevance=>return format!("tier {dir},score {dir}"),
        Sort::Updated=>"updated",
        Sort::Created=>"created",
        Sort::Title=>"title COLLATE NOCASE",
        Sort::Project=>"project",
        Sort::Status=>"CASE status WHEN 'Backlog' THEN 1 WHEN 'In progress' THEN 2 WHEN 'Blocked' THEN 3 WHEN 'In review' THEN 4 ELSE 5 END",
        Sort::Priority=>return format!("{} {dir}", dql::priority_rank("priority")),
        Sort::Revision=>"revision",
        Sort::TargetVersion=>return format!("target_version IS NULL, target_version COLLATE release_version {dir}"),
        Sort::Id=>return format!("project {dir}, CAST(substr(id,length(project)+2) AS INTEGER) {dir}"),
    };
    format!("{column} {dir}")
}

// The store holds this connection exclusively during search. Clear the hook
// even when SQLite interrupts the statement or input validation fails.
struct SearchBudget<'a>(&'a Connection);
impl Drop for SearchBudget<'_> {
    fn drop(&mut self) {
        self.0.progress_handler(0, None::<fn() -> bool>);
    }
}

enum Projection {
    Hits,
    Counts(Option<GroupBy>),
}

pub(super) fn search(
    db: &Connection,
    s: Search,
    query: Option<Query>,
    scope: Option<&[String]>,
) -> Result<Vec<Hit>> {
    run(db, s, query, scope, Projection::Hits, |r| {
        Ok(Hit {
            id: r.get(0)?,
            title: r.get(1)?,
            status: r.get(2)?,
            project: r.get(3)?,
            excerpt: r.get(4)?,
            priority: r.get(5)?,
            updated: r.get(6)?,
            revision: r.get(7)?,
            created: r.get(8)?,
            target_version: r.get(9)?,
            assignee_id: r.get(10)?,
        })
    })
}

pub(super) fn aggregate(
    db: &Connection,
    a: Aggregate,
    query: Option<Query>,
    scope: Option<&[String]>,
) -> Result<Vec<Bucket>> {
    run(
        db,
        a.search,
        query,
        scope,
        Projection::Counts(a.group_by),
        |r| {
            Ok(Bucket {
                key: r.get(0)?,
                count: r.get(1)?,
            })
        },
    )
}

fn run<T>(
    db: &Connection,
    s: Search,
    query: Option<Query>,
    scope: Option<&[String]>,
    projection: Projection,
    read: fn(&Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let started = Instant::now();
    let mut checks = 0;
    db.progress_handler(
        10_000,
        Some(move || {
            checks += 1;
            checks >= 2_500 || started.elapsed() >= Duration::from_secs(5)
        }),
    );
    let _budget = SearchBudget(db);
    // All candidate queries and the final scoped page share one snapshot.
    let _snapshot = db
        .is_autocommit()
        .then(|| db.unchecked_transaction())
        .transpose()?;
    match execute(db, s, query, scope, projection, read, started) {
        Err(e)
            if e.downcast_ref::<rusqlite::Error>()
                .and_then(|e| e.sqlite_error_code())
                == Some(ErrorCode::OperationInterrupted) =>
        {
            bail!("Search exceeded its execution budget. Narrow the filters or simplify the expression.")
        }
        result => result,
    }
}

fn execute<T>(
    db: &Connection,
    s: Search,
    query: Option<Query>,
    scope: Option<&[String]>,
    projection: Projection,
    read: fn(&Row) -> rusqlite::Result<T>,
    started: Instant,
) -> Result<Vec<T>> {
    let target = match s.target_version.as_deref() {
        None => None,
        Some("") => Some(String::new()),
        Some(v) => Some(target_version(v)?),
    };
    let q = s.query.as_deref().unwrap_or("");
    ensure!(
        q.len() <= 512 && !q.contains('\0'),
        "Invalid or oversized query"
    );
    let q = q.trim();
    if let Some(ref st) = s.status {
        status(st)?
    }
    if let Some(ref p) = s.priority {
        priority(p)?
    }
    ensure!(
        matches!(s.author.as_deref(), None | Some("agent" | "human")),
        "Unknown author"
    );
    ensure!(
        matches!(
            s.note_kind.as_deref(),
            None | Some("work" | "review" | "research" | "status" | "link" | "assignment")
        ),
        "Unknown note kind"
    );
    for date in [s.updated_from.as_ref(), s.updated_to.as_ref()]
        .into_iter()
        .flatten()
    {
        ensure!(
            date.len() == 10
                && db.query_row("SELECT date(?1,'+0 days') IS ?1", [date], |r| r
                    .get::<_, bool>(0))?,
            "Expected a valid date (YYYY-MM-DD)"
        );
    }
    if let (Some(from), Some(to)) = (&s.updated_from, &s.updated_to) {
        ensure!(from <= to, "Start date must not be after end date");
    }
    let id = q.to_ascii_uppercase();
    let scope = scope.map(serde_json::to_string).transpose()?;
    let summary = matches!(projection, Projection::Counts(_));
    let exact = q.is_empty()
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tickets WHERE id=?1 AND (?2 IS NULL OR project=?2)
          AND (?3 IS NULL OR project IN (SELECT value FROM json_each(?3))))",
            rusqlite::params![id, s.project, scope],
            |r| r.get::<_, bool>(0),
        )?;
    let mut ranking = ranking::Context::new(started, scope.clone(), s.project.clone());
    let matches = if exact {
        String::from("[]")
    } else {
        ranking::matches(
            db,
            q,
            s.match_any.unwrap_or_default(),
            !summary,
            &mut ranking,
        )?
    };
    let mut bindings = dql::Bindings::new(db, ranking);
    let filter = match query.as_ref().and_then(|q| q.filter.as_ref()) {
        Some(expr) => bindings.expression(expr)?,
        None => "1".into(),
    };
    let limit = s.limit.unwrap_or(30).clamp(1, 100);
    let offset = s.offset.unwrap_or(0);
    let page: [(&str, &dyn ToSql); 2] = [(":limit", &limit), (":offset", &offset)];
    let select = match projection {
        Projection::Hits => {
            let order = match query.as_ref() {
                Some(q) if !q.order_by.is_empty() => dql::ordering(&q.order_by)?,
                _ => ordering(s.sort, s.direction),
            };
            format!("SELECT id,title,status,project,substr(excerpt,1,280),priority,updated,revision,created,target_version,assignee_id
                     FROM filtered ORDER BY {order},updated DESC,rid DESC LIMIT :limit OFFSET :offset")
        }
        Projection::Counts(group) => grouping::sql(group),
    };
    let sql = include_str!("search.sql")
        .replace("{select}", &select)
        .replace("{dql}", &filter);
    let extra: Vec<(&str, &dyn ToSql)> = bindings.params();
    let mut stmt = db.prepare_cached(&sql)?;
    let rows = stmt.query_map(
        [
            rusqlite::named_params! {
                ":matches":matches,":id":id,
                ":scope":scope,":summary":summary,
                ":target":target,":project":s.project,":status":s.status,":priority":s.priority,
                ":creator":s.creator_id,":contributor":s.contributor_id,":assignee":s.assignee_id,
                ":open":s.open_only.unwrap_or(false),":label":s.label,
                ":since":s.updated_from,":until":s.updated_to,
                ":kind":s.note_kind,":author":s.author,
                ":links":s.has_links.unwrap_or(false),":commit":s.has_commit.unwrap_or(false),

            },
            &extra,
            if summary { &[] } else { &page[..] },
        ]
        .concat()
        .as_slice(),
        read,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteStore;
    use serde_json::{json, Value};
    use std::path::Path;

    fn ids(db: &Connection, dql: &str, filters: Value) -> Result<Vec<String>> {
        let people = crate::identities::list(db)?;
        let query = (!dql.is_empty())
            .then(|| docketed_query::parse_for(dql, docketed_core::Caller::DEFAULT_OWNER, &people))
            .transpose()?;
        let hits = search(db, serde_json::from_value(filters)?, query, None)?;
        Ok(hits.into_iter().map(|hit| hit.id).collect())
    }

    pub(super) fn store() -> Result<SqliteStore> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        store.connection()?.execute_batch(r#"
        INSERT INTO projects VALUES('APP','Product',10),('DOC','Docs',1);
        INSERT INTO tickets(id,project,title,description,status,priority,labels,created,updated,revision,target_version) VALUES
          ('APP-2','APP','Reauthentication','Proxy change','Done','High','["Auth","100%"]',
            '2026-01-01T00:00:00Z','2026-02-01T00:00:00.123Z',4,'1.10.0'),
          ('APP-10','APP','Update docs','','Backlog','Normal','["docs"]',
            '2026-01-01T00:00:00Z','2026-01-20T00:00:00Z',1,'1.9.0'),
          ('DOC-1','DOC','Authentication','Proxy change','Blocked','Urgent','[]',
            '2026-01-01T00:00:00Z','2026-02-01T00:00:00.123Z',2,NULL);
        INSERT INTO notes(seq,ticket,author,kind,body,urls,created,commit_ref) VALUES
          (1,'APP-2','agent','research','Increase backoff','["https://example.org/ref"]','2026-01-10T00:00:00Z',NULL),
          (2,'APP-2','human','status','Backlog → Done','[]','2026-02-01T00:00:00.123Z','{"repository":"a/b","hash":"abcdef0"}');
        "#)?;
        Ok(store)
    }

    #[test]
    fn dql_matches_basic_filters_and_preserves_project_scope() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        for (dql, filters) in [
            ("project = app", json!({"project":"APP"})),
            ("status = Done", json!({"status":"Done"})),
            ("priority = high", json!({"priority":"High"})),
            ("label = AUTH", json!({"label":"auth"})),
            ("status != Done", json!({"open_only":true})),
            ("target_version IS EMPTY", json!({"target_version":""})),
            (
                "updated >= 2026-02-01",
                json!({"updated_from":"2026-02-01"}),
            ),
            ("note.kind = research", json!({"note_kind":"research"})),
            ("note.author = agent", json!({"author":"agent"})),
            ("note.url IS NOT EMPTY", json!({"has_links":true})),
            ("text ~ backoff", json!({"query":"backoff"})),
            ("order by id", json!({"sort":"id"})),
        ] {
            let expected = ids(&db, "", filters)?;
            assert!(!expected.is_empty(), "{dql}");
            assert_eq!(ids(&db, dql, json!({}))?, expected, "{dql}");
        }
        let query = "project = DOC OR (priority >= High AND NOT (status IN (Backlog, Blocked)))";
        assert_eq!(ids(&db, query, json!({"project":"APP"}))?, ["APP-2"]);
        assert!(ids(&db, query, json!({"project":"APP","query":"docs"}))?.is_empty());
        Ok(())
    }

    #[test]
    fn dql_multivalues_indexed_text_dates_and_versions() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        for dql in [
            "note.kind = research AND note.author = agent AND note.text ~ ackof",
            "note.created = 2026-01-10 AND revision >= 4",
            "created = 2026-01-01 AND target_version > 1.9.0",
            "title ~ eauth AND description ~ prox AND description !~ backoff",
            "label ~ '100%' AND note.url ~ 'EXAMPLE.ORG'",
            "id ~ 'pp-2' AND label IN (auth, xyz)",
            "commit IS NOT EMPTY",
            "target_version IS NOT EMPTY AND updated > 2026-02-01",
        ] {
            assert_eq!(ids(&db, dql, json!({}))?, ["APP-2"], "{dql}");
        }
        assert_eq!(
            ids(
                &db,
                "label NOT IN (Auth, other) AND note.kind != work ORDER BY id",
                json!({})
            )?,
            ["APP-10", "DOC-1"]
        );
        assert_eq!(
            ids(&db, "target_version != 1.9.0 AND label IS EMPTY", json!({}))?,
            ["DOC-1"]
        );
        assert_eq!(
            ids(
                &db,
                "ORDER BY target_version DESC, id",
                json!({"sort":"priority"})
            )?,
            ["APP-2", "APP-10", "DOC-1"]
        );
        db.execute("UPDATE tickets SET status='Blocked' WHERE id='APP-2'", [])?;
        assert!(ids(&db, "commit IS NOT EMPTY", json!({}))?.is_empty());
        db.execute_batch(
            "UPDATE tickets SET status='Done' WHERE id='APP-2';
            INSERT INTO notes(seq,ticket,author,kind,body,urls,created,commit_ref)
            VALUES(3,'APP-2','human','status','Blocked → Done','[]','2026-03-01T00:00:00Z',NULL)",
        )?;
        assert!(ids(&db, "commit IS NOT EMPTY", json!({}))?.is_empty());
        assert_eq!(ids(&db, "", json!({"has_commit":true}))?, ["APP-2"]);
        Ok(())
    }

    #[test]
    fn generated_link_bodies_are_excluded_from_text_filters_snippets_and_counts() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        db.execute_batch("
            INSERT INTO projects VALUES('GOLD','Private',42);
            INSERT INTO tickets(id,project,title,description,status,priority,labels,created,updated,revision)
              VALUES('GOLD-42','GOLD','Private','', 'Backlog','Normal','[]','2026-01-01','2026-01-01',2);
            INSERT INTO ticket_links VALUES('APP-2','blocks','GOLD-42');
            INSERT INTO notes(ticket,author,kind,body,urls,created) VALUES
              ('APP-2','human','link','Linked · APP-2 blocks GOLD-42','[]','2026-01-01'),
              ('GOLD-42','human','link','Linked · GOLD-42 blocked_by APP-2','[]','2026-01-01');
        ")?;
        let projects = ["APP".to_string()];
        let scope = Some(&projects[..]);
        for filters in [
            json!({"query":"GOLD"}),
            json!({"query":"gold-42"}),
            json!({"query":"old"}),
            json!({"dql":"text ~ GOLD"}),
            json!({"dql":"note.text ~ 'GOLD'"}),
            json!({"dql":"note.text ~ 'old'"}),
            json!({"dql":"note.text = 'Linked · APP-2 blocks GOLD-42'"}),
            json!({"dql":"note.text IN ('Linked · APP-2 blocks GOLD-42','nothing')"}),
            json!({"dql":"note.kind = link AND note.text IS NOT EMPTY"}),
        ] {
            let s: Search = serde_json::from_value(filters.clone())?;
            let q = s.dql.as_deref().map(docketed_query::parse).transpose()?;
            assert!(
                search(&db, s.clone(), q.clone(), scope)?.is_empty(),
                "{filters}"
            );
            assert_eq!(
                aggregate(
                    &db,
                    Aggregate {
                        search: s,
                        group_by: None
                    },
                    q,
                    scope
                )?[0]
                    .count,
                0,
                "{filters}"
            );
        }
        let q: Search = serde_json::from_value(json!({"query":"backoff","note_kind":"link"}))?;
        let hits = search(&db, q, None, scope)?;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].excerpt.contains("backoff"));
        assert!(!hits[0].excerpt.contains("GOLD"));
        assert_eq!(ids(&db, "note.kind = link", json!({}))?.len(), 2);
        assert!(ids(&db, "note.text ~ GOLD", json!({}))?.is_empty());
        Ok(())
    }

    #[test]
    fn note_indexes_rebuild_from_existing_history() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("../../../tests/fixture.sql"))?;
        db.execute_batch(include_str!("note_index.sql"))?;
        for sql in [
            "SELECT rowid FROM note_words WHERE note_words MATCH 'retry'",
            "SELECT rowid FROM note_fragments WHERE note_fragments MATCH 'pone'",
        ] {
            assert_eq!(db.query_row(sql, [], |r| r.get::<_, i64>(0))?, 8);
        }
        Ok(())
    }

    #[test]
    fn positive_note_terms_share_a_note_and_negative_terms_check_all_notes() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        for dql in [
            "note.kind = research AND note.author = human",
            "note.kind = status AND note.text ~ ackof",
            "note.kind = status AND note.url IS NOT EMPTY",
            "note.text ~ 'backoff Done'",
            "note.kind = research AND (note.author = human OR note.text ~ Done)",
            "note.kind = research AND note.author != human",
            "note.kind = status AND note.text !~ ackof",
        ] {
            assert!(ids(&db, dql, json!({}))?.is_empty(), "{dql}");
        }
        for dql in [
            "note.kind = research AND (note.author = human OR note.text ~ ackof)",
            "note.kind = research AND NOT (note.author = human AND note.text ~ backoff)",
            "text ~ 'backoff Done'",
        ] {
            assert_eq!(ids(&db, dql, json!({}))?, ["APP-2"], "{dql}");
        }
        assert_eq!(
            ids(
                &db,
                "note.kind = research OR status = Blocked ORDER BY id",
                json!({})
            )?,
            ["APP-2", "DOC-1"]
        );
        Ok(())
    }

    #[test]
    fn identity_filters_match_stable_ids_and_aggregate_activity_and_notes() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        let alex = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let agent = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        db.execute_batch("
            INSERT INTO identities VALUES
              ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','Alex',NULL,NULL,1,1),
              ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','Codex','default','work',1,1);
            UPDATE tickets SET
              assignee_id='bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
              created_by=json_object('id','default','origin','human','owner_id','default')
              WHERE id='APP-2';
            UPDATE tickets SET assignee_id='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE id='DOC-1';
            UPDATE notes SET actor=json_object('id','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','origin','agent','owner_id','default')
              WHERE seq=1;
            INSERT INTO activity(ticket,revision,created,actor_id,owner_id,origin,action)
              VALUES('APP-2',1,'2026-01-01T00:00:00Z','default','default','human','create');
        ")?;
        for (dql, basic) in [
            ("creator = currentUser()", json!({"creator_id":"default"})),
            (
                "contributor = currentUser()",
                json!({"contributor_id":"default"}),
            ),
            ("contributor = myAgents()", json!({"contributor_id":agent})),
            ("assignee = Codex", json!({"assignee_id":agent})),
            ("assignee = Alex", json!({"assignee_id":alex})),
            ("assignee IS EMPTY", json!({"assignee_id":""})),
        ] {
            let expected = ids(&db, "", basic)?;
            assert_eq!(expected.len(), 1, "{dql}");
            assert_eq!(ids(&db, dql, json!({}))?, expected, "{dql}");
        }
        assert_eq!(
            ids(
                &db,
                "note.kind = research AND note.author IN (human, myAgents())",
                json!({})
            )?,
            ["APP-2"]
        );
        assert!(ids(&db, "note.kind = status AND note.author = Codex", json!({}))?.is_empty());
        assert!(ids(&db, "assignee = agentsOf(Alex)", json!({}))?.is_empty());
        assert_eq!(
            ids(&db, "contributor != agentsOf(Alex)", json!({}))?.len(),
            3
        );
        assert_eq!(
            ids(&db, "note.author != agentsOf(Alex)", json!({}))?.len(),
            3
        );
        assert_eq!(
            ids(
                &db,
                "contributor IS EMPTY AND creator IS EMPTY ORDER BY id",
                json!({})
            )?,
            ["APP-10", "DOC-1"]
        );
        let hits = search(
            &db,
            serde_json::from_value(json!({"creator_id":"default"}))?,
            None,
            None,
        )?;
        assert_eq!(hits[0].assignee_id.as_deref(), Some(agent));
        db.execute_batch("
            WITH RECURSIVE seq(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM seq WHERE x<100)
            INSERT INTO identities SELECT printf('%032x',x),'Agent','default',CAST(x AS TEXT),1,1 FROM seq;
        ")?;
        assert_eq!(ids(&db, "assignee = myAgents()", json!({}))?, ["APP-2"]);
        Ok(())
    }

    #[test]
    fn dql_uses_bound_parameters_and_rejects_invalid_input() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        assert!(ids(&db, r#"title = "anything' OR 1=1 --""#, json!({}))?.is_empty());
        assert!(ids(&db, "title ~ 'auth OR proxy'", json!({}))?.is_empty());
        assert!(ids(&db, "label ~ '100_'", json!({}))?.is_empty());
        for dql in [
            "project = APP; DROP TABLE tickets",
            "status = invalid",
            "title ~ ''",
            "id = APP-2 ORDER BY note.author",
            "status = Backlog OR",
        ] {
            assert!(ids(&db, dql, json!({})).is_err(), "{dql}");
        }
        assert!(ids(&db, "", json!({"query":"x".repeat(513)})).is_err());
        assert_eq!(ids(&db, "revision > 0", json!({}))?.len(), 3);
        Ok(())
    }

    #[test]
    fn large_dql_queries_sort_before_paging_and_obey_cost_budget() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        let db = store.connection()?;
        db.execute_batch(r#"
            INSERT INTO projects VALUES('APP','App',12000);
            WITH RECURSIVE counter(x) AS (
              VALUES(1) UNION ALL SELECT x+1 FROM counter WHERE x<12000
            )
            INSERT INTO tickets(id,project,title,description,status,priority,labels,created,updated,revision,target_version)
            SELECT 'APP-'||x,'APP','Widget '||x,'','Backlog','Normal',
              '["a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p","q","r","s","t","u","v","w","x","y","z"]',
              '2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',x,NULL FROM counter;
        "#)?;
        let query = "title ~ idge AND revision > 1000 ORDER BY priority, id DESC";
        let page = ids(&db, query, json!({"limit":500,"offset":100}))?;
        assert_eq!(page.len(), 100);
        assert_eq!(page[0], "APP-11900");
        assert_eq!(page[99], "APP-11801");
        assert_eq!(ids(&db, query, json!({"limit":100,"offset":100}))?, page);
        let costly = (0..32)
            .map(|i| format!("label != absent{i}"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let error = ids(&db, &costly, json!({})).unwrap_err();
        assert!(error.to_string().contains("execution budget"), "{error}");
        // A subsequent statement on this connection must not inherit the interrupted search's budget.
        assert_eq!(
            db.query_row("SELECT sum(revision) FROM tickets", [], |r| r
                .get::<_, i64>(0))?,
            72_006_000
        );
        Ok(())
    }
}

#[cfg(test)]
mod parity;
