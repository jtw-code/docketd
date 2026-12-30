//! Saved views keep the original search, including relative DQL dates.
//! Loading or restoring a view must not parse its DQL or execute a search.
use crate::identities;
use anyhow::{bail, ensure, Context, Result};
use docketed_core::{
    model::{Operation, SavedView},
    required, Conflict,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;

fn load(db: &Connection, owner: Option<&str>) -> Result<Vec<SavedView>> {
    let mut stmt = db.prepare(
        "SELECT id,owner,name,pinned,search,revision,
               (SELECT json_group_array(viewer ORDER BY viewer)
                  FROM view_shares WHERE view_id=v.id)
           FROM saved_views v
          WHERE ?1 IS NULL OR owner=?1 OR id IN
                (SELECT view_id FROM view_shares WHERE viewer=?1)
          ORDER BY owner,pinned DESC,name",
    )?;
    let rows = stmt.query_map([owner], |row| {
        let raw: String = row.get(4)?;
        let search = serde_json::from_str(&raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
        })?;
        Ok(SavedView {
            id: row.get(0)?,
            owner: row.get(1)?,
            shared_with: serde_json::from_str(&row.get::<_, String>(6)?).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    6,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })?,
            name: row.get(2)?,
            pinned: row.get(3)?,
            search,
            revision: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn list(db: &Connection, owner: &str) -> Result<Vec<SavedView>> {
    load(db, Some(owner))
}

pub(super) fn export(db: &Connection) -> Result<Vec<SavedView>> {
    load(db, None)
}

pub(super) fn validate_recipients(
    db: &Connection,
    owner: &str,
    recipients: &[String],
    keep_inactive: impl Fn(&str) -> Result<bool>,
) -> Result<()> {
    let mut seen = HashSet::new();
    for id in recipients {
        ensure!(
            id != owner && id != docketed_core::Caller::DEFAULT_OWNER && seen.insert(id),
            "Choose distinct people other than yourself and Default User"
        );
        let person = identities::get(db, id)?;
        ensure!(person.owner_id.is_none(), "Only people can receive shares");
        // Retain shares from before deactivation during edits and restore.
        ensure!(
            person.active || keep_inactive(id)?,
            "Choose an active recipient"
        );
    }
    Ok(())
}

fn persist(
    db: &Connection,
    view: &SavedView,
    expected: Option<i64>,
    restoring: bool,
) -> Result<()> {
    ensure!(
        required(&view.owner, usize::MAX),
        "Missing saved view owner"
    );
    ensure!(
        required(&view.name, 100) && view.name == view.name.trim(),
        "Use a view name of 1–100 bytes without leading or trailing whitespace"
    );
    ensure!(
        view.id.len() == 32
            && view
                .id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "Invalid saved view ID"
    );
    ensure!(view.revision > 0, "Invalid saved view revision");
    validate_recipients(db, &view.owner, &view.shared_with, |id| {
        Ok(restoring
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM view_shares WHERE view_id=? AND viewer=?)",
                params![view.id, id],
                |r| r.get::<_, bool>(0),
            )?)
    })?;
    let search = serde_json::to_string(&view.search)?;
    let result = if let Some(previous) = expected {
        db.execute(
            "UPDATE saved_views SET name=?,pinned=?,search=?,revision=?
             WHERE id=? AND owner=? AND revision=?",
            params![
                view.name,
                view.pinned,
                search,
                view.revision,
                view.id,
                view.owner,
                previous
            ],
        )
    } else {
        db.execute(
            "INSERT INTO saved_views(id,owner,name,pinned,search,revision) VALUES(?,?,?,?,?,?)",
            params![
                view.id,
                view.owner,
                view.name,
                view.pinned,
                search,
                view.revision
            ],
        )
    };
    match result {
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            bail!("A saved view with this name already exists")
        }
        Ok(0) => return stale(db, &view.id, &view.owner),
        Ok(_) => (),
        Err(error) => return Err(error.into()),
    }
    db.execute("DELETE FROM view_shares WHERE view_id=?", [&view.id])?;
    let mut insert = db.prepare_cached("INSERT INTO view_shares(view_id,viewer) VALUES(?,?)")?;
    for id in &view.shared_with {
        insert.execute(params![view.id, id])?;
    }
    Ok(())
}

pub(super) fn restore(db: &Connection, view: &SavedView) -> Result<()> {
    ensure!(
        identities::get(db, &view.owner)?.owner_id.is_none(),
        "Saved views must belong to people"
    );
    persist(db, view, None, true)
}

fn stale(db: &Connection, id: &str, owner: &str) -> Result<()> {
    let revision = db
        .query_row(
            "SELECT revision FROM saved_views WHERE id=? AND owner=?",
            params![id, owner],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .context("Saved view not found")?;
    bail!(Conflict(revision))
}

pub(super) fn write(db: &Connection, op: Operation, owner: &str) -> Result<Value> {
    ensure!(
        identities::require_active(db, owner)?.owner_id.is_none(),
        "Saved views must belong to people"
    );
    match op {
        Operation::SaveView(input) => {
            let (id, revision) = match (input.id, input.expected_revision) {
                (None, None) => (
                    db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?,
                    1,
                ),
                (Some(id), Some(previous)) if previous > 0 => (
                    id,
                    previous
                        .checked_add(1)
                        .context("Saved view revision exhausted")?,
                ),
                _ => bail!("Supply both id and expected_revision to edit an existing view"),
            };
            // The caller's transaction binds the old recipients, revision
            // comparison and share replacement to one snapshot.
            let mut shared_with = match input.shared_with {
                Some(ids) => ids,
                None if input.expected_revision.is_some() => {
                    let mut stmt = db.prepare(
                        "SELECT viewer FROM view_shares JOIN saved_views ON view_id=id
                         WHERE id=? AND owner=?",
                    )?;
                    let rows = stmt.query_map(params![id, owner], |r| r.get(0))?;
                    rows.collect::<rusqlite::Result<_>>()?
                }
                None => Vec::new(),
            };
            shared_with.sort_unstable();
            let view = SavedView {
                id,
                owner: owner.into(),
                shared_with,
                name: input.name.trim().into(),
                pinned: input.pinned,
                search: input.search,
                revision,
            };
            persist(db, &view, input.expected_revision, false)?;
            Ok(json!(view))
        }
        Operation::DeleteView(input) => {
            let changed = db.execute(
                "DELETE FROM saved_views WHERE id=? AND owner=? AND revision=?",
                params![input.id, owner, input.expected_revision],
            )?;
            if changed == 0 {
                stale(db, &input.id, owner)?;
            }
            Ok(json!({"deleted":input.id}))
        }
        _ => bail!("Expected a saved view mutation"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteStore;
    use docketed_core::model::{DeleteView, SaveView};
    use docketed_storage::ArchiveStore;
    use std::path::Path;

    fn save(
        name: &str,
        id: Option<&str>,
        expected_revision: Option<i64>,
        pinned: bool,
    ) -> Operation {
        Operation::SaveView(SaveView {
            id: id.map(str::to_owned),
            expected_revision,
            shared_with: None,
            name: name.to_owned(),
            pinned,
            search: serde_json::from_value(json!({
                "dql":"updated < -7d", "sort":"priority", "label":"api", "project":"APP"
            }))
            .unwrap(),
        })
    }

    #[test]
    fn names_order_owner_isolation_and_revision_checks() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        let db = store.connection()?;
        let person = |name: &str| {
            identities::save(
                &db,
                docketed_core::model::SaveIdentity {
                    id: None,
                    expected_revision: None,
                    name: name.into(),
                    owner_id: None,
                    instance: None,
                    active: true,
                },
            )
        };
        let (alice, bob) = (person("Alice")?, person("Bob")?);
        let (alice, bob) = (alice.id.as_str(), bob.id.as_str());
        let create = |owner: &str, name: &str| write(&db, save(name, None, None, false), owner);
        let view = create(alice, "  Triage ")?;
        assert_eq!(view["name"], "Triage");
        assert_eq!(view["owner"], alice);
        let id = view["id"].as_str().unwrap();
        assert_eq!(id.len(), 32);
        assert_eq!(view["revision"], 1);
        for name in ["TRIAGE", " ", &"x".repeat(101)] {
            assert!(create(alice, name).is_err());
        }
        create(bob, "TRIAGE")?;
        create(alice, "A")?;
        let edit = |owner| write(&db, save("Pinned", Some(id), Some(1), true), owner);
        let delete = |owner, expected_revision| {
            write(
                &db,
                Operation::DeleteView(DeleteView {
                    id: id.into(),
                    expected_revision,
                }),
                owner,
            )
        };
        assert!(edit(bob).unwrap_err().to_string().contains("not found"));
        assert!(delete(bob, 1)
            .unwrap_err()
            .to_string()
            .contains("not found"));
        assert!(write(&db, save("A", Some(id), Some(1), false), alice).is_err());
        assert!(write(&db, save("X", Some(id), None, false), alice).is_err());
        assert!(write(&db, save("X", None, Some(1), false), alice).is_err());
        let updated = edit(alice)?;
        assert_eq!(updated["revision"], 2);
        assert_eq!(json!(list(&db, alice)?[0]), updated);
        assert_eq!(list(&db, bob)?.len(), 1);
        for error in [edit(alice).unwrap_err(), delete(alice, 1).unwrap_err()] {
            assert_eq!(error.downcast_ref::<Conflict>().unwrap().0, 2);
        }
        assert_eq!(delete(alice, 2)?, json!({"deleted":id}));
        assert_eq!(list(&db, alice)?[0].name, "A");
        assert_eq!(export(&db)?.len(), 2);
        Ok(())
    }

    #[test]
    fn views_survive_backup_without_executing_broken_queries() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        write(
            &*store.connection()?,
            save("Triage", None, None, true),
            docketed_core::Caller::DEFAULT_OWNER,
        )?;
        let mut backup = store.export()?;
        // A view written by an older client can contain unsupported DQL.
        backup.saved_views[0].search.dql = Some("removed_field = 1".into());
        let dest = SqliteStore::open(Path::new(":memory:"))?;
        let mut duplicate = backup.clone();
        duplicate.saved_views.push(duplicate.saved_views[0].clone());
        assert!(dest.restore(duplicate).is_err());
        assert!(dest.export()?.saved_views.is_empty());
        dest.restore(serde_json::from_value(json!(backup))?)?;
        assert_eq!(json!(dest.export()?), json!(backup));
        // Even with no project, a saved view makes a destination non-empty.
        let empty = SqliteStore::open(Path::new(":memory:"))?.export()?;
        assert!(dest.restore(empty).is_err());
        Ok(())
    }
}
