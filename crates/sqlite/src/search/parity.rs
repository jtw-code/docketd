//! Compare to the original one-row-per-ticket FTS5 ranking and excerpts.
//! The reference index is constructed only by this test.
use super::*;
use docketed_storage::ArchiveStore;
use serde_json::json;

type Ranked = (i64, String, f64, i64);

fn compare(db: &Connection, q: &str, any: bool) -> Result<()> {
    let (words, parts, required) = search_terms(q, any);
    let mut stmt = db.prepare_cached(
        "WITH w AS MATERIALIZED (
            SELECT rowid AS rid,substr(snippet(old_words,-1,'','','…',22),1,280) AS excerpt,
                   bm25(old_words,6,2,3,1) AS score, 0 AS tier
            FROM old_words WHERE old_words MATCH ?1
        )
        SELECT * FROM w UNION ALL
        SELECT rowid,substr(snippet(old_parts,-1,'','','…',64),1,280),bm25(old_parts,6,2,3,1),1
        FROM old_parts WHERE old_parts MATCH ?2
          AND rowid NOT IN (SELECT rid FROM w)
          AND (?3 IS NULL OR rowid IN (SELECT rowid FROM old_words WHERE old_words MATCH ?3))
        ORDER BY 1",
    )?;
    let expected = stmt
        .query_map(rusqlite::params![words, parts, required], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<Ranked>>>()?;
    let mut actual: Vec<Ranked> = serde_json::from_str(&ranking::matches(
        db,
        q,
        any,
        true,
        &mut ranking::Context::new(Instant::now(), None, None),
    )?)?;
    actual.sort_by_key(|r| r.0);
    assert_eq!(
        expected.len(),
        actual.len(),
        "{q} {any}: {expected:?} actual {actual:?}"
    );
    for ((id, text, score, tier), (rid, excerpt, rank, t)) in expected.iter().zip(&actual) {
        assert_eq!((id, tier), (rid, t), "{q} {any}");
        assert_eq!(
            text,
            &excerpt.chars().take(280).collect::<String>(),
            "{q} {any} ticket {id}"
        );
        assert!(
            (score - rank).abs() < 1e-12,
            "{q} {any} ticket {id}: {score} vs {rank}"
        );
    }
    Ok(())
}

#[test]
fn index_parity_on_ticket_edits_unicode_fragments_and_cross_note_phrases() -> Result<()> {
    let store = tests::store()?;
    let db = store.connection()?;
    db.execute_batch("
        UPDATE tickets SET description='Intro: Über café 世界' WHERE id='APP-2';
        INSERT INTO notes(ticket,author,kind,body,urls,created) VALUES
            ('APP-2','human','work','Punctuation. CAFE: Über über 世界 αβγδ','[]','2026-05-01'),
            ('APP-10','human','work','first auth','[]','2026-05-01'),
            ('APP-10','human','link','Unauthorized GOLD-41','[]','2026-05-01'),
            ('APP-10','human','work','second 100% front','[]','2026-05-01'),
            ('APP-10','human','work','end','[]','2026-05-01'),
            ('APP-10','human','work','last','[]','2026-05-01');
        WITH RECURSIVE series(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM series WHERE x<80)
        INSERT INTO notes(ticket,author,kind,body,urls,created)
            SELECT 'APP-2','human','research','café: append '||x||'. Next line: Another example.','[]','2026-05-01' FROM series;
        CREATE VIRTUAL TABLE old_words USING fts5(title,description,labels,notes,id);
        INSERT INTO old_words(rowid,title,description,labels,notes,id)
            SELECT t.rowid,t.title,t.description,t.labels,coalesce(
            (SELECT group_concat(char(10)||body,'' ORDER BY seq)
             FROM searchable_notes WHERE ticket=t.id),''),t.id FROM tickets t;
        CREATE VIRTUAL TABLE old_parts USING fts5(title,description,labels,notes,id,tokenize='trigram');
        INSERT INTO old_parts(rowid,title,description,labels,notes,id) SELECT rowid,* FROM old_words;
    ")?;
    let changes = db.total_changes();
    for any in [false, true] {
        for q in [
            "auth",
            "auth*",
            "auth proxy",
            "uth",
            "thent docs",
            "docs backoff",
            "done* ackof",
            "auth-Second",
            "front-end",
            "front-end*",
            "\"front end last\"",
            "\"auth second\"",
            "\"first auth\" ond",
            "café",
            "ÜBER",
            "über 世界",
            "βγδ",
            "café last",
            "append line",
            "line append example",
            "line:",
            "append 59",
            "\"example café\"",
            "ther",
            "ther énd",
            "afé xam",
            "100%",
            "%",
            "???",
            "a ...",
            "... auth",
            "%%*",
            "first 1",
            "a a a",
            "a-*",
            "app-2",
            "append-47",
            "append 7*",
        ] {
            compare(&db, q, any)?;
        }
    }
    assert_eq!(
        changes,
        db.total_changes(),
        "query must never write an index"
    );
    Ok(())
}

#[test]
fn deep_history_is_incremental_scoped_and_recoverable() -> Result<()> {
    let store = tests::store()?;
    {
        let db = store.connection()?;
        db.execute_batch(
            "
            CREATE TEMP TRIGGER never_rewrite_documents BEFORE UPDATE ON documents
              BEGIN SELECT RAISE(ABORT,'unexpected ticket reindex'); END;
            WITH RECURSIVE series(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM series WHERE x<1000)
            INSERT INTO notes(ticket,author,kind,body,urls,created)
                SELECT 'APP-2','agent','research','observation '||x,'[]','2026-05-01' FROM series;
            INSERT INTO notes(ticket,author,kind,body,urls,created) VALUES
                ('APP-2','human','link','Linked GOLD-7','[]','2026-05-01'),
                ('APP-2','human','work','cobaltbeacon','[]','2026-05-01');
        ",
        )?;
    }
    let restored = crate::SqliteStore::open(std::path::Path::new(":memory:"))?;
    restored.restore(store.export()?)?;
    for store in [store, restored] {
        let db = store.connection()?;
        let changes = db.total_changes();
        let s: Search =
            serde_json::from_value(json!({"query":"backoff cob* \"1000 cobaltbeacon\""}))?;
        let hits = search(&db, s.clone(), None, Some(&["APP".into()]))?;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].excerpt.contains("cobaltbeacon"));
        assert!(!hits[0].excerpt.contains("GOLD"));
        assert!(search(&db, s.clone(), None, Some(&["DOC".into()]))?.is_empty());
        let a = Aggregate {
            search: s,
            group_by: None,
        };
        for (field, n) in [("text", 1), ("note.text", 0)] {
            let q = docketed_query::parse(&format!("{field} ~ '\"1000 cobaltbeacon\"'"))?;
            assert_eq!(aggregate(&db, a.clone(), Some(q), None)?[0].count, n);
        }
        assert_eq!(changes, db.total_changes());
    }
    Ok(())
}

#[test]
fn history_budget_refuses_partial_results_and_recovers() -> Result<()> {
    let store = tests::store()?;
    let db = store.connection()?;
    // Simulate a candidate exceeding the in-memory history limit without
    // allocating megabytes of fixture FTS text.
    db.execute(
        "UPDATE search_lengths SET note_chars=3000000 WHERE id='APP-2'",
        [],
    )?;
    let q: Search = serde_json::from_value(json!({"query":"proxy"}))?;
    for (query, dql) in [
        (q.clone(), None),
        (
            serde_json::from_value(json!({}))?,
            Some(docketed_query::parse("text ~ proxy")?),
        ),
    ] {
        let scope = ["DOC".to_string()];
        let hits = search(&db, query.clone(), dql.clone(), Some(&scope))?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "DOC-1");
        assert_eq!(
            aggregate(
                &db,
                Aggregate {
                    search: query.clone(),
                    group_by: None
                },
                dql.clone(),
                Some(&scope)
            )?[0]
                .count,
            1
        );
        let mut narrowed = query;
        narrowed.project = Some("DOC".into());
        assert_eq!(search(&db, narrowed, dql, None)?[0].id, "DOC-1");
    }
    let err = search(&db, q.clone(), None, None).unwrap_err();
    assert!(err.to_string().contains("execution budget"));
    db.execute(
        "UPDATE search_lengths SET note_chars=0 WHERE id='APP-2'",
        [],
    )?;
    assert_eq!(search(&db, q, None, None)?.len(), 2);
    Ok(())
}
