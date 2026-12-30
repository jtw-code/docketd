//! Installation-local identity bindings. Only verified server callbacks can
//! create or renew a lease. Never match a display name or email to an account.
use super::*;
use crate::audit;

pub(super) fn configure(
    db: &Connection,
    issuer: Option<&str>,
    enforced: bool,
    profile: Option<&str>,
    freshness: i64,
) -> Result<()> {
    ensure!(
        !enforced || issuer.is_some(),
        "OIDC enforcement requires an issuer"
    );
    let resume = profile.is_some()
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM oidc_policy WHERE profile=? AND issuer=? AND enforced=?)",
            params![profile, issuer, enforced],
            |r| r.get::<_, bool>(0),
        )?;
    if let Some(issuer) = issuer {
        ensure!(
            required(issuer, 2048) && issuer == issuer.trim(),
            "Invalid OIDC issuer"
        );
        ensure!(
            enrolled(db)?,
            "Enroll a local recovery administrator before enabling OIDC"
        );
        db.execute(
            "INSERT INTO oidc_policy(singleton,issuer,enforced) VALUES(1,?,?)
             ON CONFLICT(singleton) DO UPDATE SET issuer=excluded.issuer,enforced=excluded.enforced",
            params![issuer,enforced],
        )?;
        db.execute(
            "UPDATE oidc_policy SET profile=?,freshness=?",
            params![profile, freshness],
        )?;
        ensure!(!enforced || db.query_row("SELECT EXISTS(SELECT 1 FROM auth_admins)", [], |r| r.get::<_,bool>(0))?,
             "Enforced OIDC requires an active local administrator with an unrestricted writable non-expiring recovery token");
    } else if db.execute("DELETE FROM oidc_policy", [])? == 0 {
        return Ok(());
    }
    if resume {
        db.execute("UPDATE auth_credentials SET digest=NULL,revoked_at=unixepoch() WHERE oidc AND revoked_at IS NULL AND id NOT IN (SELECT credential FROM oidc_devices)",[])?;
        // Directory timestamps survive restarts but never advance at startup.
        return audit::append(db, None, None, "configure_oidc", None, "ok");
    }
    // Role mapping can change even when the issuer is unchanged. Keep the
    // claim high-water mark and require fresh browser verification on startup.
    db.execute(
        "UPDATE oidc_bindings SET lease_until=0, directory_until=0",
        [],
    )?;
    db.execute(
        "UPDATE auth_credentials SET digest=NULL,revoked_at=unixepoch()
         WHERE revoked_at IS NULL AND (oidc OR (parent_id IS NOT NULL AND
            (?1 OR principal_id IN (SELECT i.id FROM identities i
             JOIN oidc_bindings b ON b.user_id=coalesce(i.owner_id,i.id)))))",
        [enforced],
    )?;
    audit::append(db, None, None, "configure_oidc", None, "ok")
}

struct Binding {
    role: Option<String>,
    lease: i64,
    current: bool,
    managed: bool,
}
fn binding(db: &Connection, owner: &str) -> Result<Option<Binding>> {
    Ok(db.query_row(
        "SELECT mapped_role, CASE WHEN (SELECT freshness FROM oidc_policy)>0 THEN directory_until ELSE lease_until END,EXISTS(SELECT 1 FROM oidc_policy p WHERE p.issuer=b.issuer),coalesce((SELECT freshness>0 FROM oidc_policy),0)
           FROM oidc_bindings b WHERE user_id=?",
        [owner], |row| Ok(Binding {role: row.get(0)?,lease: row.get(1)?,current:row.get(2)?,managed:row.get(3)?})
    ).optional()?)
}

pub(super) fn bound(db: &Connection, owner: &str) -> Result<bool> {
    Ok(binding(db, owner)?.is_some())
}

pub(super) fn check(
    db: &Connection,
    credential: &Credential,
    grant: &Grant,
    agent: bool,
    time: i64,
) -> Result<Option<i64>> {
    let Some(binding) = binding(db, &grant.user_id)? else {
        ensure!(
            credential.kind != "oidc"
                && !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM oidc_policy WHERE enforced)",
                    [],
                    |r| r.get::<_, bool>(0)
                )?,
            INVALID
        );
        return Ok(credential.expires_at);
    };
    ensure!(
        binding.current && binding.role.as_deref() == Some(role_name(grant.role)),
        INVALID
    );
    // A manually issued token or its child cannot stand in for a human login.
    ensure!(agent != (credential.kind == "oidc"), INVALID);
    if binding.managed && binding.lease <= time {
        bail!(docketed_storage::auth::MembershipUnavailable);
    }
    ensure!(binding.lease > time, INVALID);
    Ok(Some(
        credential
            .expires_at
            .map_or(binding.lease, |t| t.min(binding.lease)),
    ))
}

pub(super) fn check_target(db: &Connection, id: &str) -> Result<()> {
    let person = identities::get(db, id)?;
    let owner = person.owner_id.as_deref().unwrap_or(id);
    ensure!(binding(db, owner)?.is_some_and(|b| b.current), Forbidden);
    Ok(())
}

pub(super) fn issue_allowed(db: &Connection, caller: &Credential, id: &str) -> Result<()> {
    let person = identities::require_active(db, id)?;
    let owner = person.owner_id.as_deref().unwrap_or(id);
    if let Some(binding) = binding(db, owner)? {
        // Administrators may provision a bound user's agent, but only the
        // callback may mint a credential for the bound person.
        ensure!(
            person.owner_id.is_some()
                && binding.current
                && binding.lease > now(db)?
                && binding.role.is_some(),
            Forbidden
        );
    } else {
        ensure!(caller.kind != "oidc", Forbidden);
    }
    Ok(())
}

pub(super) fn grant_allowed(
    db: &Connection,
    caller: &Credential,
    id: &str,
    role: Role,
) -> Result<()> {
    if let Some(binding) = binding(db, id)? {
        ensure!(
            binding.current && binding.role.as_deref() == Some(role_name(role)),
            Forbidden
        );
    } else {
        ensure!(caller.kind != "oidc", Forbidden);
    }
    Ok(())
}

struct Prior {
    user: Option<String>,
    role: Option<String>,
    issued_at: i64,
    lease: i64,
}

// A verified refusal must commit its revocations and audit row, while a
// storage failure must roll the whole login back. Keep those outcomes separate.
pub(super) fn login(
    db: &Connection,
    login: OidcLogin,
    request: Option<u128>,
) -> Result<Result<Value>> {
    let time = now(db)?;
    let denied = |user: Option<&str>| -> Result<Result<Value>> {
        audit::append(db, None, request, "oidc_login", user, "denied")?;
        Ok(Err(Forbidden.into()))
    };
    if !required(&login.subject, 255)
        || login.issued_at <= 0
        || login.issued_at > time + 60
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM oidc_policy WHERE issuer=?)",
            [&login.issuer],
            |r| r.get::<_, bool>(0),
        )?
    {
        return denied(None);
    }
    let prior=db.query_row(
        "SELECT user_id,mapped_role,issued_at,lease_until FROM oidc_bindings WHERE issuer=? AND subject=?",
        params![login.issuer,login.subject],|r|Ok(Prior {user:r.get(0)?,role:r.get(1)?,issued_at:r.get(2)?,lease:r.get(3)?})
    ).optional()?;
    let old = prior.as_ref();
    let user = old.and_then(|p| p.user.as_deref());
    if old.is_some_and(|p| login.issued_at < p.issued_at) {
        return denied(user);
    }
    let role = login.role.map(role_name);
    let same_second = old.is_some_and(|p| p.issued_at == login.issued_at);
    let changed = old.is_some_and(|p| p.role.as_deref() != role);
    if role.is_none() || (same_second && changed) {
        // Keep a tombstone even if denial precedes first provisioning.
        db.execute(
            "INSERT INTO oidc_bindings(issuer,subject,issued_at,lease_until) VALUES(?,?,?,0)
             ON CONFLICT(issuer,subject) DO UPDATE SET
                issued_at=excluded.issued_at,lease_until=0,mapped_role=NULL",
            params![login.issuer, login.subject, login.issued_at],
        )?;
        if let Some(id) = user {
            db.execute(
                "UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL WHERE revoked_at IS NULL
                   AND (principal_id=?1 OR principal_id IN (SELECT id FROM identities WHERE owner_id=?1))",
                [id])?;
        }
        return denied(user);
    }
    if login.expires_at <= time
        || login.expires_at <= login.issued_at
        || (same_second && old.is_some_and(|p| p.lease <= time))
        || (user.is_none() && !login.provision)
    {
        return denied(user);
    }
    let role = login.role.context("Missing OIDC role")?;
    let name = login.name.trim();
    let label = if required(name, 100) {
        name
    } else {
        "SSO user"
    };
    let mut grant = if let Some(id) = user {
        let person = identities::get(db, id)?;
        if !person.active || person.owner_id.is_some() {
            return denied(user);
        }
        if person.name != label {
            identities::save(
                db,
                SaveIdentity {
                    id: Some(id.into()),
                    expected_revision: Some(person.revision),
                    name: label.into(),
                    owner_id: None,
                    instance: None,
                    active: true,
                },
            )?;
        }
        if changed {
            // A pre-promotion browser secret must not acquire elevated access.
            db.execute(
                "UPDATE auth_credentials SET digest=NULL,revoked_at=unixepoch()
                        WHERE principal_id=? AND oidc AND revoked_at IS NULL",
                [id],
            )?;
        }
        grant_for(db, id)?
    } else {
        let person = identities::save(
            db,
            SaveIdentity {
                id: None,
                expected_revision: None,
                name: label.into(),
                owner_id: None,
                instance: None,
                active: true,
            },
        )?;
        Grant {
            user_id: person.id,
            role,
            projects: if role == Role::Admin {
                None
            } else {
                Some(Vec::new())
            },
            create_projects: role == Role::Admin,
        }
    };
    if grant.role == Role::Admin && role != Role::Admin {
        grant.create_projects = false;
    }
    grant.role = role;
    let grant = set_grant(db, grant)?;
    let expires_at = old
        .filter(|_| same_second)
        .map_or(login.expires_at, |p| p.lease.min(login.expires_at));
    db.execute(
        "INSERT INTO oidc_bindings(issuer,subject,user_id,issued_at,lease_until,mapped_role) VALUES(?,?,?,?,?,?)
         ON CONFLICT(issuer,subject) DO UPDATE SET user_id=excluded.user_id,issued_at=excluded.issued_at,
            lease_until=excluded.lease_until,mapped_role=excluded.mapped_role",
        params![login.issuer,login.subject,grant.user_id,login.issued_at,expires_at,role_name(role)]
    )?;
    db.execute("UPDATE oidc_bindings SET directory_until=min(?1,unixepoch()+(SELECT freshness FROM oidc_policy)) WHERE user_id=?2",params![expires_at,grant.user_id])?;
    let issued = issue(
        db,
        Issue {
            principal_id: &grant.user_id,
            name: "SSO session",
            projects: None,
            write: true,
            expires_at: Some(expires_at),
            parent_id: None,
            oidc: true,
        },
    )?;
    let mut access = effective(
        db,
        &credential(db, issued["id"].as_str().context("Missing credential ID")?)?,
    )?;
    access.request_id = request;
    audit::append(
        db,
        Some(&access),
        None,
        "oidc_login",
        Some(&grant.user_id),
        "ok",
    )?;
    Ok(Ok(issued))
}
