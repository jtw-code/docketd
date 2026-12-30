//! SQLite schema versions and portable JSON versions evolve independently.
use anyhow::{ensure, Context, Result};
use docketed_core::model::{Archive, Ticket};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

pub(super) const ARCHIVE_VERSION: u32 = 11;

// Entry n upgrades SQLite user_version n to n + 1. Version zero covers
// both an empty database and the original unversioned desktop schema.
const MIGRATIONS: &[fn(&Connection) -> Result<()>] = &[
    |db| {
        db.execute_batch(include_str!("schema.sql"))?;
        if !db
            .prepare("SELECT * FROM notes")?
            .column_names()
            .contains(&"commit_ref")
        {
            db.execute("ALTER TABLE notes ADD COLUMN commit_ref TEXT", [])?;
        }
        super::migrate_legacy_projects(db)
    },
    |db| Ok(db.execute_batch(include_str!("fragments.sql"))?),
    |db| {
        db.execute("ALTER TABLE tickets ADD COLUMN target_version TEXT", [])?;
        Ok(())
    },
    |db| Ok(db.execute_batch(include_str!("storage/links.sql"))?),
    |db| Ok(db.execute_batch(include_str!("views.sql"))?),
    |db| Ok(db.execute_batch(include_str!("identities.sql"))?),
    |db| Ok(db.execute_batch(include_str!("activity.sql"))?),
    |db| Ok(db.execute_batch(include_str!("note_index.sql"))?),
    |db| Ok(db.execute_batch(include_str!("auth.sql"))?),
    |db| Ok(db.execute_batch(include_str!("scoped_index.sql"))?),
    |db| Ok(db.execute_batch(include_str!("audit.sql"))?),
    |db| Ok(db.execute_batch(include_str!("view_shares.sql"))?),
    |db| Ok(db.execute_batch(include_str!("dashboards.sql"))?),
    |db| Ok(db.execute_batch(include_str!("oidc.sql"))?),
    |db| Ok(db.execute_batch(include_str!("incremental.sql"))?),
    |db| {
        Ok(db.execute_batch(
            "ALTER TABLE tickets ADD COLUMN pull_request_url TEXT;
         ALTER TABLE tickets ADD COLUMN target_branch TEXT;",
        )?)
    },
    |db| Ok(db.execute_batch(include_str!("delegation.sql"))?),
    |db| Ok(db.execute_batch(include_str!("oauth.sql"))?),
    |db| Ok(db.execute_batch(include_str!("renewal.sql"))?),
];

fn schema_version(db: &Connection) -> Result<usize> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(
        (0..=MIGRATIONS.len() as i64).contains(&version),
        "Unsupported SQLite schema version {version} (supported 0–{}). Keep the data directory intact. Install a compatible docketed release or restore a backup into an empty installation. See docs/recovery.md.",
        MIGRATIONS.len()
    );
    Ok(version as usize)
}

impl super::SqliteStore {
    /// Open an existing database for a consistent export without creating a
    /// missing source, migrating a legacy file or changing its journal mode.
    /// Use normal read-only locking so committed WAL frames remain visible.
    pub fn open_for_backup(path: &std::path::Path) -> Result<Self> {
        ensure!(
            path.is_file(),
            "Backup requires an existing SQLite database file"
        );
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version = schema_version(&db)?;
        ensure!(
            version == MIGRATIONS.len(),
            "Backup requires SQLite schema {}, found {version}. Use the matching docketed release or upgrade a copy of the data directory first.",
            MIGRATIONS.len()
        );
        Ok(Self {
            db: std::sync::Mutex::new(db),
        })
    }
}

pub(super) fn migrate(db: &mut Connection) -> Result<()> {
    // Refuse unknown files before taking a write lock or changing journal mode.
    let version = schema_version(db)?;
    super::search::tokenizer::register(db)?;
    db.pragma_update(None, "foreign_keys", true)?;
    if version < MIGRATIONS.len() {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Another process may have completed the upgrade while we waited.
        let start = schema_version(&tx)?;
        for (index, apply) in MIGRATIONS.iter().enumerate().skip(start) {
            let next = index + 1;
            apply(&tx).with_context(|| {
                format!("SQLite migration {index} to {next} failed. Keep the data directory intact and see docs/recovery.md.")
            })?;
            tx.pragma_update(None, "user_version", next as i64)?;
        }
        tx.commit()?;
    }
    // WAL is persistent and SQLite only permits this change outside a transaction.
    db.execute_batch("PRAGMA journal_mode=WAL")?;
    Ok(())
}

pub(super) fn ticket_sequence(ticket: &Ticket) -> Result<i64> {
    let seq = ticket
        .id
        .strip_prefix(&format!("{}-", ticket.project))
        .context("Project mismatch")?
        .parse::<i64>()?;
    ensure!(
        seq > 0 && format!("{}-{seq}", ticket.project) == ticket.id,
        "Invalid ID"
    );
    Ok(seq)
}

pub(super) fn validate_archive(a: &Archive) -> Result<()> {
    ensure!(
        (1..=ARCHIVE_VERSION).contains(&a.version),
        "Unsupported archive version {} (supported 1–{ARCHIVE_VERSION}). Keep the original file and use a compatible docketed release or restore an earlier backup. See docs/recovery.md.",
        a.version
    );
    ensure!(
        a.version >= 11
            || a.tickets
                .iter()
                .all(|t| t.pull_request_url.is_none() && t.target_branch.is_none()),
        "Pull requests require archive version 11 or later"
    );
    ensure!(
        a.version >= 10 || a.dashboards.is_empty(),
        "Dashboards require archive version 10 or later"
    );
    // Earlier exports only recorded ticket IDs, so restore derives the last
    // number used in each project from those IDs.
    if a.version >= 5 || !a.project_counters.is_empty() {
        ensure!(
            a.project_counters.len() == a.projects.len()
                && a.projects
                    .iter()
                    .all(|p| a.project_counters.get(&p.prefix).is_some_and(|&n| n >= 0)),
            "Expected one nonnegative ID counter per project"
        );
        for ticket in &a.tickets {
            let seq = ticket_sequence(ticket)?;
            ensure!(
                a.project_counters
                    .get(&ticket.project)
                    .is_some_and(|&last| last >= seq),
                "Project counter missing or below ticket ID {}",
                ticket.id
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteStore;
    use docketed_storage::ArchiveStore;
    use serde_json::json;
    use std::path::Path;

    fn legacy_db() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("../../../tests/fixture.sql"))?;
        Ok(db)
    }

    fn scalar(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn every_supported_schema_upgrades_once_and_indexes_the_old_notes() -> Result<()> {
        for version in 0..=MIGRATIONS.len() {
            let mut db = legacy_db()?;
            crate::search::tokenizer::register(&db)?;
            for step in &MIGRATIONS[..version] {
                step(&db)?;
            }
            if version < 2 {
                // Simulate an incomplete external export of the legacy index.
                db.execute("DELETE FROM ft", [])?;
            }
            db.pragma_update(None, "user_version", version as i64)?;
            migrate(&mut db)?;
            assert_eq!(schema_version(&db)?, MIGRATIONS.len());
            assert_eq!(
                scalar(&db, "SELECT seq FROM projects WHERE prefix='LAB'"),
                42
            );
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM note_words WHERE note_words MATCH 'retry'"
                ),
                1
            );
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM note_fragments WHERE note_fragments MATCH 'pone'"
                ),
                1
            );
            let changes = db.total_changes();
            migrate(&mut db)?;
            assert_eq!(changes, db.total_changes());
        }
        Ok(())
    }

    #[test]
    fn incremental_upgrade_is_atomic_and_preserves_history_on_retry() -> Result<()> {
        let mut db = legacy_db()?;
        for step in &MIGRATIONS[..14] {
            step(&db)?;
        }
        // The new counters are created after the old aggregate is cleared.
        db.execute_batch("PRAGMA user_version=14; CREATE TABLE search_lengths(conflict INTEGER);")?;
        assert!(migrate(&mut db).is_err());
        assert_eq!(schema_version(&db)?, 14);
        assert_eq!(
            scalar(&db, "SELECT count(*) FROM ft WHERE ft MATCH 'retry'"),
            1
        );
        db.execute_batch(
            "DROP TABLE search_lengths;
            INSERT INTO notes(ticket,author,kind,body,urls,created)
                VALUES('LAB-42','agent','work','after rollback','[]','2026-05-01');",
        )?;
        assert_eq!(
            scalar(&db, "SELECT count(*) FROM ft WHERE ft MATCH 'rollback'"),
            1
        );
        migrate(&mut db)?;
        assert_eq!(
            scalar(&db, "SELECT count(*) FROM documents WHERE notes<>''"),
            0
        );
        assert_eq!(
            scalar(
                &db,
                "SELECT note_words FROM search_lengths WHERE id='LAB-42'"
            ),
            5
        );
        let s = serde_json::from_value(json!({"query":"\"retry after rollback\""}))?;
        let hits = crate::search::search(&db, s, None, None)?;
        assert_eq!(hits[0].id, "LAB-42");
        assert_eq!(hits[0].excerpt, "\nUse exponential retry\nafter rollback");
        Ok(())
    }

    #[test]
    fn dashboard_upgrade_is_atomic_and_preserves_existing_views() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        for step in &MIGRATIONS[..12] {
            step(&db)?;
        }
        db.execute_batch(
            "PRAGMA user_version=12;
             INSERT INTO saved_views(id,owner,name,pinned,search,revision)
                VALUES(lower(hex(randomblob(16))),'default','Inbox',1,'{}',3);
             CREATE TABLE dashboard_shares(conflict INTEGER);",
        )?;
        assert!(migrate(&mut db).is_err());
        assert_eq!(schema_version(&db)?, 12);
        assert_eq!(
            scalar(
                &db,
                "SELECT count(*) FROM sqlite_schema WHERE name='dashboards'"
            ),
            0
        );
        db.execute("DROP TABLE dashboard_shares", [])?;
        migrate(&mut db)?;
        assert_eq!(schema_version(&db)?, MIGRATIONS.len());
        assert!(crate::dashboards::list(&db, None)?.is_empty());
        assert_eq!(crate::views::list(&db, "default")?[0].revision, 3);
        Ok(())
    }

    #[test]
    fn failure_in_final_step_rolls_back_all_steps_and_allows_retry() -> Result<()> {
        let mut db = legacy_db()?;
        // Fail after both the original FTS table and its triggers have been replaced.
        db.execute("CREATE TABLE searchable_notes(conflict INTEGER)", [])?;
        assert!(migrate(&mut db).is_err());
        assert_eq!(schema_version(&db)?, 0);
        assert_eq!(
            scalar(&db, "SELECT count(*) FROM ft WHERE ft MATCH 'retry'"),
            1
        );
        assert_eq!(
            scalar(
                &db,
                "SELECT count(*) FROM sqlite_schema WHERE name IN ('documents', 'fragments', 'identities', 'activity', 'note_words')"
            ),
            0
        );
        assert_eq!(
            scalar(
                &db,
                "SELECT count(*) FROM pragma_table_info('notes') WHERE name='commit_ref'"
            ),
            0
        );
        db.execute("DROP TABLE searchable_notes", [])?;
        migrate(&mut db)?;
        assert_eq!(schema_version(&db)?, MIGRATIONS.len());
        Ok(())
    }

    #[test]
    fn old_link_history_stays_private_after_upgrade_rebuild_and_restart() -> Result<()> {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        {
            let db = Connection::open(&path)?;
            for step in &MIGRATIONS[..9] {
                step(&db)?;
            }
            db.pragma_update(None, "user_version", 9)?;
            db.execute_batch("
                INSERT INTO projects VALUES('LAB','Lab',1);
                INSERT INTO tickets(id,project,title,description,status,priority,labels,created,updated,revision)
                    VALUES('LAB-1','LAB','Fix','', 'Backlog','Normal','[]','2026-01-01','2026-01-01',3);
                INSERT INTO notes(ticket,author,kind,body,urls,created) VALUES
                    ('LAB-1','agent','work','Visible research','[]','2026-01-01'),
                    ('LAB-1','agent','link','Linked · LAB-1 blocks GOLD-42','[]','2026-01-01'),
                    ('LAB-1','agent','link','Unlinked · LAB-1 blocks GOLD-42','[]','2026-01-01');
            ")?;
            assert_eq!(
                scalar(&db, "SELECT count(*) FROM ft WHERE ft MATCH 'gold'"),
                1
            );
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM note_words WHERE note_words MATCH 'gold'"
                ),
                2
            );
        }
        for restart in [false, true] {
            let store = SqliteStore::open(&path)?;
            let db = store.connection()?;
            for (table, hidden, visible) in [
                ("ft", "gold", "fix"),
                ("note_words", "gold", "research"),
                ("fragments", "old", "fix"),
                ("note_fragments", "old", "esea"),
            ] {
                let count = |term| {
                    scalar(
                        &db,
                        &format!("SELECT count(*) FROM {table} WHERE {table} MATCH '{term}'"),
                    )
                };
                assert_eq!(count(hidden), 0);
                assert_eq!(count(visible), 1);
                if !restart {
                    db.execute_batch(&format!("INSERT INTO {table}({table}) VALUES('rebuild')"))?;
                }
            }
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM notes WHERE body LIKE '%GOLD-42%'"
                ),
                2
            );
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn backup_open_is_read_only_includes_wal_and_never_upgrades_the_source() -> Result<()> {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        assert!(SqliteStore::open_for_backup(&path).is_err());
        assert!(!path.exists());
        std::fs::write(&path, b"not a database")?;
        assert!(SqliteStore::open_for_backup(&path).is_err());
        assert_eq!(std::fs::read(&path)?, b"not a database");
        std::fs::remove_file(&path)?;

        Connection::open(&path)?.execute_batch(include_str!("schema.sql"))?;
        let legacy = std::fs::read(&path)?;
        assert!(SqliteStore::open_for_backup(&path).is_err());
        assert_eq!(std::fs::read(&path)?, legacy);
        {
            let writer = SqliteStore::open(&path)?;
            let reader = SqliteStore::open_for_backup(&path)?;
            assert!(reader.connection()?.is_readonly("main")?);
            writer
                .connection()?
                .execute("INSERT INTO projects VALUES('LAB','Lab',0)", [])?;
            let backup = reader.export()?;
            assert_eq!(backup.projects[0].prefix, "LAB");
            assert_eq!(json!(backup), json!(writer.export()?));
        }
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn unsupported_schema_is_refused_before_modifying_the_file() -> Result<()> {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        Connection::open(&path)?.execute_batch("PRAGMA user_version = 999")?;
        let original = std::fs::read(&path)?;
        let error = SqliteStore::open(&path).err().expect("unsupported schema");
        assert!(error.to_string().contains("999"));
        assert!(error.to_string().contains("backup"));
        assert_eq!(std::fs::read(&path)?, original);
        std::fs::remove_file(&path)?;
        Ok(())
    }

    // Construct the old wire formats directly, without serializing today's model.
    fn archive(version: u32) -> Archive {
        let created = "2026-12-01T00:00:00Z";
        let payload = json!({"op":"create_ticket","input":{
            "project": if version == 1 {None} else {Some("DKT")},
            "title":"Prototype","description":null,"labels":null,
            "priority":null,"status":null,"request_id":"a"
        }});
        let receipt = json!({"id":"DKT-7","revision":1,"note":null});
        let mut data = json!({
            "version":version,
            "projects":[{"prefix":"DKT","name":"Docket"}],
            "tickets":[{"id":"DKT-7","project":"DKT","title":"Prototype","description":"",
                "status":"Done","priority":"Normal","labels":[],"revision":2,
                "created":created,"updated":created}],
            "notes":[{"seq":9,"ticket":"DKT-7","kind":"status","author":"agent",
                "text":"Backlog → Done","urls":[],"created":created,
                "commit":{"repository":"demo/app","branch":"stable","hash":"123abcd"}}],
            "requests":[["agent:a",payload.to_string(),receipt.to_string()]]
        });
        if version >= 3 {
            data["tickets"][0]["target_version"] = json!("2.0.0-rc.1");
        }
        if version >= 4 {
            let mut linked = data["tickets"][0].clone();
            linked["id"] = json!("DKT-2");
            data["tickets"].as_array_mut().unwrap().push(linked);
            data["links"] = json!([{"id":"DKT-2","relation":"blocks","target_id":"DKT-7"}]);
        }
        if version >= 5 {
            data["project_counters"] = json!({"DKT":12});
        }
        if version >= 6 {
            data["saved_views"] = json!([{
                "id":"0123456789abcdef0123456789abcdef",
                "owner":"default", "name":"Weekly review", "revision":3,
                "pinned":true, "search":{"project":"DKT","dql":"updated >= startOfWeek()"}
            }]);
        }
        if version >= 7 {
            data["identities"] = json!([{
                "id":"default", "name":"Default User", "owner_id":null,
                "instance":null, "active":true, "revision":1
            }]);
        }
        if version >= 8 {
            let actor = json!({"id":"default","owner_id":"default","origin":"agent"});
            data["tickets"][0]["created_by"] = actor.clone();
            data["tickets"][0]["updated_by"] = actor.clone();
            data["tickets"][0]["closed_by"] = actor.clone();
            data["tickets"][0]["assignee_id"] = json!("default");
            data["notes"][0]["actor"] = actor.clone();
            data["activity"] = json!([
                {"ticket":"DKT-7","revision":1,"created":created,"actor":actor,"action":"create"},
                {"ticket":"DKT-7","revision":2,"created":created,"actor":actor,"action":"update"}
            ]);
        }
        serde_json::from_value(data).unwrap()
    }

    #[test]
    fn restore_historical_archives_and_recover_from_new_backup() -> Result<()> {
        for version in 1..=ARCHIVE_VERSION {
            let store = SqliteStore::open(Path::new(":memory:"))?;
            store.restore(archive(version))?;
            let backup = store.export()?;
            assert_eq!(backup.version, ARCHIVE_VERSION);
            assert_eq!(
                backup.project_counters["DKT"],
                if version >= 5 { 12 } else { 7 }
            );
            assert_eq!(backup.links.len(), usize::from(version >= 4));
            assert_eq!(backup.saved_views.len(), usize::from(version >= 6));
            assert_eq!(backup.identities.len(), 1);
            assert_eq!(backup.identities[0].id, "default");
            let ticket = backup.tickets.iter().find(|t| t.id == "DKT-7").unwrap();
            assert_eq!(
                ticket.assignee_id.as_deref(),
                (version >= 8).then_some("default")
            );
            assert_eq!(ticket.created_by.is_some(), version >= 8);
            assert_eq!(backup.notes[0].actor.is_some(), version >= 8);
            assert_eq!(backup.activity.len(), if version >= 8 { 2 } else { 0 });
            assert_eq!(backup.notes[0].seq, 9);
            assert_eq!(
                backup.notes[0].commit.as_ref().unwrap().branch.as_deref(),
                Some("stable")
            );
            assert_eq!(
                backup.tickets[0].target_version.as_deref(),
                (version >= 3).then_some("2.0.0-rc.1")
            );
            assert_eq!(backup.requests, archive(2).requests);
            let bytes = serde_json::to_vec(&backup)?;
            let recovered = SqliteStore::open(Path::new(":memory:"))?;
            recovered.restore(serde_json::from_slice(&bytes)?)?;
            assert_eq!(serde_json::to_vec(&recovered.export()?)?, bytes);
            let db = recovered.db.lock().unwrap();
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM note_words WHERE note_words MATCH 'Backlog'"
                ),
                1
            );
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM note_fragments WHERE note_fragments MATCH 'cklo'"
                ),
                1
            );
        }
        Ok(())
    }

    #[test]
    fn invalid_archives_leave_an_empty_store_available_for_recovery() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        let empty = store.export()?;
        let error = store.restore(archive(999)).unwrap_err();
        assert!(error.to_string().contains("backup"));
        let mut invalid = archive(5);
        invalid.project_counters.insert("DKT".into(), 6);
        assert!(store.restore(invalid).is_err());
        let mut incomplete = archive(5);
        incomplete.project_counters.clear();
        assert!(store.restore(incomplete).is_err());
        // A duplicate request fails after tickets, links and notes were inserted.
        let mut duplicate = archive(5);
        duplicate.requests.push(duplicate.requests[0].clone());
        assert!(store.restore(duplicate).is_err());
        assert_eq!(json!(store.export()?), json!(empty));
        store.restore(archive(5))?;
        assert_eq!(store.export()?.links.len(), 1);
        Ok(())
    }
}
