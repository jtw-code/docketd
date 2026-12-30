//! Verified provider observations only. Fetches happen outside the write lock.
//! Recheck binding, freshness, revocation and ordering when committing them.
use super::*;
use crate::audit;
use docketed_storage::auth::{SyncAction, SyncJob};

pub(super) fn jobs(db: &Connection, devices: bool) -> Result<Vec<SyncJob>> {
    if devices {
        let idle = delegation::policy(db)?.idle_days * 86400;
        db.execute(
            "UPDATE auth_credentials SET digest=NULL,revoked_at=unixepoch()
          WHERE revoked_at IS NULL AND id IN (SELECT credential FROM oidc_devices
          WHERE deadline<=unixepoch() OR coalesce(last_used_at,issued_at)<=unixepoch()-?1)",
            [idle],
        )?;
        return super::super::all(db,"SELECT b.subject,d.credential,d.sealed FROM oidc_devices d
            JOIN auth_credentials c ON c.id=d.credential JOIN oidc_bindings b ON b.user_id=c.principal_id
            JOIN oidc_policy p ON p.issuer=b.issuer WHERE d.renew_at<=unixepoch()
            AND b.mapped_role IS NOT NULL AND c.revoked_at IS NULL",
            |r|Ok(SyncJob{subject:r.get(0)?,device:Some((r.get(1)?,r.get(2)?))}));
    }
    super::super::all(db,"SELECT b.subject FROM oidc_bindings b JOIN oidc_policy p ON p.issuer=b.issuer
        JOIN identities u ON b.user_id=u.id WHERE u.active AND b.mapped_role IS NOT NULL AND EXISTS
        (SELECT 1 FROM auth_credentials c JOIN identities i ON i.id=c.principal_id WHERE coalesce(i.owner_id,i.id)=u.id
        AND c.revoked_at IS NULL AND (c.expires_at>unixepoch() OR c.id IN (SELECT credential FROM oidc_devices)))",
        |r|Ok(SyncJob{subject:r.get(0)?,device:None}))
}
fn schedule(time: i64, expires: i64) -> i64 {
    expires - ((expires - time) / 3).clamp(1, 60)
}
pub(super) fn sync(db: &Connection, op: SyncAction) -> Result<()> {
    let time = now(db)?;
    match op {
        SyncAction::Configure {
            issuer,
            enforced,
            profile,
            freshness,
        } => oidc::configure(db, Some(&issuer), enforced, Some(&profile), freshness),
        SyncAction::Attach {
            credential: id,
            sealed,
        } => {
            let current = credential(db, &id)?;
            ensure!(
                current.kind == "oidc" && current.revoked_at.is_none(),
                INVALID
            );
            let p = delegation::policy(db)?;
            let deadline = current.issued_at.saturating_add(p.human_days * 86400);
            let expires = current.expires_at.context(INVALID)?.min(deadline);
            db.execute(
                "UPDATE auth_credentials SET expires_at=? WHERE id=?",
                params![expires, id],
            )?;
            db.execute(
                "INSERT INTO oidc_devices VALUES(?,?,?,?)",
                params![id, sealed, deadline, schedule(time, expires)],
            )?;
            Ok(())
        }
        SyncAction::End { credential: id } => {
            if credential(db, &id)?.kind == "oidc" {
                revoke(db, &id)?;
                audit::append(db, None, None, "device_expired", Some(&id), "ok")?;
            }
            Ok(())
        }
        SyncAction::Renew {
            credential: id,
            sealed,
            claims,
        } => {
            let (owner,deadline,role):(String,i64,String)=db.query_row("SELECT b.user_id,d.deadline,b.mapped_role FROM oidc_devices d JOIN auth_credentials c ON c.id=d.credential
              JOIN oidc_bindings b ON b.user_id=c.principal_id JOIN oidc_policy p ON b.issuer=p.issuer
              WHERE d.credential=?1 AND b.issuer=?2 AND b.subject=?3 AND c.revoked_at IS NULL AND d.deadline>unixepoch()",
              params![id,claims.issuer,claims.subject],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            let expires = claims.expires_at.min(deadline);
            ensure!(expires > time, INVALID);
            if claims.role.map(role_name) != Some(role.as_str()) {
                // A refresh cannot promote an existing device. Reconcile any
                // reduction immediately and require interactive authorization.
                reconcile(db, &claims.subject, claims.issued_at, claims.role, false)?;
                db.execute(
                    "UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL WHERE id=?",
                    [id],
                )?;
                return Ok(());
            }
            db.execute(
                "UPDATE oidc_devices SET sealed=?,renew_at=? WHERE credential=?",
                params![sealed, schedule(time, expires), id],
            )?;
            db.execute(
                "UPDATE auth_credentials SET expires_at=? WHERE id=?",
                params![expires, id],
            )?;
            db.execute("UPDATE oidc_bindings SET lease_until=max(lease_until,?1),issued_at=max(issued_at,?2) WHERE user_id=?3",params![expires,claims.issued_at,owner])?;
            audit::append(db, None, None, "device_renew", Some(&id), "ok")
        }
        SyncAction::Reconcile {
            subject,
            checked,
            role,
        } => reconcile(db, &subject, checked, role, true),
    }
}
fn reconcile(
    db: &Connection,
    subject: &str,
    checked: i64,
    role: Option<Role>,
    directory: bool,
) -> Result<()> {
    let (owner,prior,issued,fresh):(String,String,i64,i64)=db.query_row(
      "SELECT user_id,mapped_role,issued_at,freshness FROM oidc_bindings JOIN oidc_policy USING(issuer)
       WHERE subject=? AND mapped_role IS NOT NULL",[subject],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    if checked < issued && role.is_some() {
        return Ok(());
    }
    if role.is_none() {
        db.execute("UPDATE oidc_bindings SET lease_until=0,directory_until=0,mapped_role=NULL,issued_at=max(issued_at,unixepoch()) WHERE user_id=?",[&owner])?;
        db.execute("UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL WHERE revoked_at IS NULL AND
           (principal_id=?1 OR principal_id IN (SELECT id FROM identities WHERE owner_id=?1))",[&owner])?;
        return audit::append(db, None, None, "membership_removed", Some(&owner), "ok");
    }
    let role = role.context(INVALID)?;
    if role_name(role) != prior {
        let mut g = grant_for(db, &owner)?;
        // Never elevate an agent on the strength of a background lookup.
        if role == Role::Viewer || (role == Role::Member && g.role == Role::Admin) {
            g.role = role;
            g.create_projects = false;
            set_grant(db, g)?;
            db.execute(
                "UPDATE oidc_bindings SET mapped_role=? WHERE user_id=?",
                params![role_name(role), owner],
            )?;
            db.execute("UPDATE auth_credentials SET digest=NULL,revoked_at=unixepoch() WHERE principal_id=? AND oidc AND revoked_at IS NULL",[&owner])?;
            audit::append(db, None, None, "membership_reduced", Some(&owner), "ok")?;
        }
    }
    db.execute("UPDATE oidc_bindings SET issued_at=max(issued_at,?2),directory_until=CASE WHEN ?3 THEN ?4 ELSE directory_until END WHERE user_id=?1",
        params![owner,checked,directory,checked.saturating_add(fresh)])?;
    Ok(())
}
