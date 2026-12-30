//! Stable principals. Ownership is immutable, while labels and availability
//! may change without altering any historical references.
use anyhow::{bail, ensure, Context, Result};
use docketed_core::{
    model::{Identity, SaveIdentity},
    required, Caller, Conflict,
};
use rusqlite::{params, Connection, OptionalExtension, Row};

fn identity(row: &Row<'_>) -> rusqlite::Result<Identity> {
    Ok(Identity {
        id: row.get(0)?,
        name: row.get(1)?,
        owner_id: row.get(2)?,
        instance: row.get(3)?,
        active: row.get(4)?,
        revision: row.get(5)?,
    })
}

pub(super) fn list(db: &Connection) -> Result<Vec<Identity>> {
    super::all(
        db,
        "SELECT id,name,owner_id,instance,active,revision FROM identities
                    ORDER BY owner_id IS NOT NULL,name COLLATE NOCASE,id",
        identity,
    )
}

pub(super) fn get(db: &Connection, id: &str) -> Result<Identity> {
    db.query_row(
        "SELECT id,name,owner_id,instance,active,revision FROM identities WHERE id=?",
        [id],
        identity,
    )
    .optional()?
    .context("Unknown identity")
}

fn human_owner(db: &Connection, id: &str) -> Result<Identity> {
    let owner = get(db, id)?;
    ensure!(owner.owner_id.is_none(), "An agent must belong to a human");
    Ok(owner)
}

// Calling or newly assigning a principal must respect both switches. An
// owner's deactivation leaves the agent's own active setting intact.
pub(super) fn require_active(db: &Connection, id: &str) -> Result<Identity> {
    let actor = get(db, id)?;
    ensure!(actor.active, "Identity is inactive");
    if let Some(owner) = &actor.owner_id {
        ensure!(human_owner(db, owner)?.active, "Agent owner is inactive");
    }
    Ok(actor)
}

fn persist(
    db: &Connection,
    actor: &Identity,
    expected: Option<i64>,
    require_active_owner: bool,
) -> Result<()> {
    ensure!(
        actor.id.len() == 32
            && actor
                .id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "Expected a 32-character lowercase hexadecimal identity ID"
    );
    ensure!(actor.revision > 0, "Invalid identity revision");
    let valid = |s: &str| required(s, 100) && s.trim() == s;
    ensure!(
        valid(&actor.name) && actor.instance.as_deref().is_none_or(valid),
        "Use a name and optional instance label of 1–100 bytes each"
    );
    if let Some(owner) = &actor.owner_id {
        let person = human_owner(db, owner)?;
        // Only creation and reactivation require an active owner. Restoring,
        // renaming and disabling existing agents remain possible.
        ensure!(
            !require_active_owner || person.active,
            "Agent owner is inactive"
        );
    } else {
        ensure!(
            actor.instance.is_none(),
            "Only agents may have an instance label"
        );
    }
    let result = match expected {
        Some(previous) => db.execute(
            "UPDATE identities SET name=?,instance=?,active=?,revision=? WHERE id=? AND revision=?",
            params![
                actor.name,
                actor.instance,
                actor.active,
                actor.revision,
                actor.id,
                previous
            ],
        ),
        None => db.execute(
            "INSERT INTO identities(id,name,owner_id,instance,active,revision) VALUES(?,?,?,?,?,?)",
            params![
                actor.id,
                actor.name,
                actor.owner_id,
                actor.instance,
                actor.active,
                actor.revision
            ],
        ),
    };
    match result {
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            bail!("This owner already has an agent with the same name and instance")
        }
        Ok(0) => bail!(Conflict(get(db, &actor.id)?.revision)),
        Ok(_) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn save(db: &Connection, input: SaveIdentity) -> Result<Identity> {
    let (id, revision, require_active_owner) = match (input.id, input.expected_revision) {
        (None, None) => (
            db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?,
            1,
            true,
        ),
        (Some(id), Some(previous)) => {
            ensure!(
                id != Caller::DEFAULT_OWNER,
                "The default identity is reserved"
            );
            let current = get(db, &id)?;
            ensure!(current.revision == previous, Conflict(current.revision));
            ensure!(
                current.owner_id == input.owner_id,
                "Identity type and agent ownership cannot change"
            );
            (
                id,
                previous
                    .checked_add(1)
                    .context("Identity revision exhausted")?,
                input.active && !current.active,
            )
        }
        _ => bail!("Supply both id and expected_revision to edit an identity"),
    };
    let actor = Identity {
        id,
        revision,
        owner_id: input.owner_id,
        active: input.active,
        name: input.name.trim().into(),
        instance: input.instance.map(|s| s.trim().into()),
    };
    persist(db, &actor, input.expected_revision, require_active_owner)?;
    Ok(actor)
}

pub(super) fn restore(db: &Connection, archive: &[Identity], version: u32) -> Result<()> {
    if version < 7 && archive.is_empty() {
        return Ok(());
    }
    // The destination already contains the reserved, immutable local user.
    let mut defaults = archive.iter().filter(|i| i.id == Caller::DEFAULT_OWNER);
    let user = defaults.next().context("Missing default identity")?;
    ensure!(
        defaults.next().is_none()
            && user.name == "Default User"
            && user.active
            && user.owner_id.is_none()
            && user.instance.is_none()
            && user.revision == 1,
        "Invalid default identity"
    );
    // Accept any archive order but validate humans before their agents.
    for agent in [false, true] {
        for actor in archive
            .iter()
            .filter(|i| i.id != Caller::DEFAULT_OWNER && i.owner_id.is_some() == agent)
        {
            persist(db, actor, None, false)?;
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

    fn create(name: &str, owner: Option<&str>, instance: Option<&str>) -> SaveIdentity {
        SaveIdentity {
            id: None,
            expected_revision: None,
            name: name.into(),
            active: true,
            owner_id: owner.map(str::to_owned),
            instance: instance.map(str::to_owned),
        }
    }

    fn edit(actor: &Identity, name: &str, active: bool) -> SaveIdentity {
        SaveIdentity {
            id: Some(actor.id.clone()),
            expected_revision: Some(actor.revision),
            active,
            ..create(name, actor.owner_id.as_deref(), actor.instance.as_deref())
        }
    }

    #[test]
    fn names_can_repeat_while_identity_and_ownership_stay_stable() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        let db = store.connection()?;
        let default = require_active(&db, Caller::DEFAULT_OWNER)?;
        assert_eq!(default.name, "Default User");
        assert!(save(&db, edit(&default, "Someone", false)).is_err());
        assert!(save(&db, create(" ", None, None)).is_err());
        assert!(save(&db, create("Alice", None, Some("work"))).is_err());
        let one = save(&db, create(" Alex ", None, None))?;
        let two = save(&db, create("Alex", None, None))?;
        assert_eq!(one.name, two.name);
        assert_ne!(one.id, two.id);
        let a = save(&db, create("Codex", Some(&one.id), Some(" Work ")))?;
        let b = save(&db, create("Codex", Some(&two.id), Some("Work")))?;
        assert_ne!(a.id, b.id);
        assert!(save(&db, create("codex", Some(&one.id), Some("work"))).is_err());
        save(&db, create("Codex", Some(&one.id), Some("Home")))?;
        assert!(save(&db, create("Agent", Some(&a.id), None)).is_err());
        let mut transfer = edit(&a, "Codex", true);
        transfer.owner_id = Some(two.id.clone());
        assert!(save(&db, transfer).is_err());
        let renamed = save(&db, edit(&one, "Alex A.", true))?;
        assert_eq!(
            get(&db, &a.id)?.owner_id.as_deref(),
            Some(renamed.id.as_str())
        );
        let error = save(&db, edit(&one, "stale", false)).unwrap_err();
        assert_eq!(error.downcast_ref::<Conflict>().unwrap().0, 2);
        let inactive = save(&db, edit(&renamed, "Alex A.", false))?;
        assert!(require_active(&db, &a.id).is_err());
        assert!(require_active(&db, &one.id).is_err());
        assert!(require_active(&db, &b.id).is_ok());
        assert!(save(&db, create("Other", Some(&one.id), None)).is_err());
        let disabled = save(&db, edit(&a, "Codex", false))?;
        assert!(save(&db, edit(&disabled, "Codex", true)).is_err());
        save(&db, edit(&inactive, "Alex A.", true))?;
        assert!(require_active(&db, &a.id).is_err());
        save(&db, edit(&disabled, "Codex", true))?;
        assert_eq!(
            require_active(&db, &a.id)?.instance.as_deref(),
            Some("Work")
        );
        Ok(())
    }

    #[test]
    fn archive_restores_people_before_agents_and_rejects_orphaned_agents() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        {
            let db = store.connection()?;
            let user = save(&db, create("Alex", None, None))?;
            save(&db, create("Codex", Some(&user.id), None))?;
            save(&db, edit(&user, "Al", false))?;
        }
        let original = store.export()?;
        let dest = SqliteStore::open(Path::new(":memory:"))?;
        let mut invalid = original.clone();
        invalid
            .identities
            .retain(|i| i.id == Caller::DEFAULT_OWNER || i.owner_id.is_some());
        assert!(dest.restore(invalid).is_err());
        let mut missing = original.clone();
        missing.identities.clear();
        assert!(dest.restore(missing).is_err());
        assert_eq!(dest.export()?.identities.len(), 1);
        let mut reversed = original.clone();
        reversed.identities.reverse();
        dest.restore(reversed)?;
        assert_eq!(json!(dest.export()?), json!(original));
        let empty = SqliteStore::open(Path::new(":memory:"))?.export()?;
        assert!(dest.restore(empty).is_err());
        Ok(())
    }
}
