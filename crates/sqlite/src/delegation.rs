//! Member operations are deliberately separate from workspace administration.
//! All mutations share the authentication transaction and its redacted audit.
use super::*;
use docketed_storage::auth::AccessPolicy;

pub(super) fn policy(db: &Connection) -> Result<AccessPolicy> {
    let raw: String = db.query_row("SELECT policy FROM access_policy", [], |r| r.get(0))?;
    Ok(serde_json::from_str(&raw)?)
}

pub(super) fn deadline(db: &Connection, principal: &str, time: i64) -> Result<i64> {
    let p = policy(db)?;
    let days = if identities::get(db, principal)?.owner_id.is_some() {
        p.max_agent_days
    } else {
        p.max_human_days
    };
    Ok(time.saturating_add(days.saturating_mul(86400)))
}

pub(super) fn managed(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM delegations WHERE grant_id=?)",
        [id],
        |r| r.get(0),
    )?)
}

// A later promotion or project re-add must not expand prior consent. Legacy
// administrator-issued credentials retain their documented intersection rules.
pub(super) fn narrow(db: &Connection, g: &Grant) -> Result<()> {
    db.execute(
        "UPDATE auth_credentials AS c SET
       writable=CASE WHEN ?2 THEN writable ELSE 0 END,
       projects=CASE WHEN ?3 IS NULL THEN projects ELSE
           (SELECT json_group_array(value) FROM json_each(c.projects)
            WHERE value IN (SELECT value FROM json_each(?3))) END
       WHERE revoked_at IS NULL AND principal_id IN (SELECT id FROM identities WHERE owner_id=?1)
       AND coalesce(parent_id,id) IN (SELECT grant_id FROM delegations)",
        params![
            g.user_id,
            g.role != Role::Viewer,
            g.projects.as_ref().map(serde_json::to_string).transpose()?
        ],
    )?;
    Ok(())
}

fn owned(db: &Connection, a: &Access, id: &str) -> Result<()> {
    ensure!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM identities WHERE id=? AND owner_id=?)",
            params![id, a.actor.id],
            |r| r.get::<_, bool>(0)
        )?,
        Forbidden
    );
    Ok(())
}
pub(super) struct Approval {
    pub principal: String,
    pub name: String,
    pub projects: Vec<String>,
    pub write: bool,
    pub expires: i64,
}

pub(super) fn approve(
    db: &Connection,
    current: &Credential,
    a: &Access,
    grant: Approval,
    client: Option<&str>,
) -> Result<Value> {
    ensure!(
        a.actor.origin == Caller::Human && a.can_write() && (policy(db)?.self_service || a.admin()),
        Forbidden
    );
    owned(db, a, &grant.principal)?;
    ensure!(
        !grant.projects.is_empty() && grant.projects.iter().all(|p| a.can_read(p)),
        Forbidden
    );
    oidc::issue_allowed(db, current, &grant.principal)?;
    let time = now(db)?;
    let authority = if current.kind == "oidc" {
        None
    } else {
        ensure!(
            current.expires_at.is_none_or(|t| grant.expires <= t),
            Forbidden
        );
        Some(current.parent_id.as_ref().unwrap_or(&current.id))
    };
    ensure!(
        grant.expires > time && grant.expires <= deadline(db, &grant.principal, time)?,
        "Expiry outside workspace policy"
    );
    let mut result = issue(
        db,
        Issue {
            principal_id: &grant.principal,
            name: &grant.name,
            projects: Some(grant.projects),
            write: grant.write,
            expires_at: Some(grant.expires),
            parent_id: None,
            oidc: false,
        },
    )?;
    db.execute(
        "INSERT INTO delegations(grant_id,authority_id,client) VALUES(?,?,?)",
        params![result["id"].as_str(), authority, client],
    )?;
    if client.is_some() {
        result.as_object_mut().unwrap().remove("secret");
    }
    Ok(result)
}

pub(super) fn manage_owner(
    db: &Connection,
    current: &Credential,
    a: &Access,
    op: Manage,
) -> Result<Value> {
    ensure!(a.actor.origin == Caller::Human, Forbidden);
    let owner = &a.actor.id;
    let limits = policy(db)?;
    let can_end_sessions = current.kind == "oidc" || (a.can_write() && current.projects.is_none());
    match op {
        Manage::SetAccessPolicy { policy: p } => {
            ensure!(a.admin(), Forbidden);
            ensure!(
                p.human_days > 0
                    && p.agent_days > 0
                    && p.idle_days > 0
                    && p.max_human_days >= p.human_days
                    && p.max_agent_days >= p.agent_days
                    && p.access_seconds > 0
                    && [p.max_human_days, p.max_agent_days, p.idle_days]
                        .iter()
                        .all(|&days| days
                            .checked_mul(86400)
                            .and_then(|v| v.checked_add(now(db).ok()?))
                            .is_some()),
                "Invalid duration or maximum"
            );
            db.execute(
                "UPDATE access_policy SET policy=?",
                [serde_json::to_string(&p)?],
            )?;
            Ok(json!(p))
        }
        Manage::VerifyConnection { id, credential_id } => {
            let c = credential(db, &credential_id).map_err(|_| Forbidden)?;
            owned(db, a, &c.principal_id)?;
            ensure!(
                c.last_used_at.is_some()
                    && can_manage(a, &c)
                    && c.parent_id.as_ref().unwrap_or(&c.id) == &id
                    && managed(db, &id)?,
                Forbidden
            );
            let access = effective(db, &c).map_err(|_| Forbidden)?;
            // OAuth grants are never the presented credential. Their live
            // child is the one reported by whoami through the chosen route.
            ensure!(!access.mcp_only || c.parent_id.is_some(), Forbidden);
            Ok(json!(access))
        }
        Manage::MyAgents => {
            let oauth: bool =
                db.query_row("SELECT EXISTS(SELECT 1 FROM oauth_clients)", [], |r| {
                    r.get(0)
                })?;
            let agents: Vec<_> = identities::list(db)?
                .into_iter()
                .filter(|u| u.owner_id.as_ref() == Some(owner))
                .collect();
            let mut statement=db.prepare(&format!("{COLUMNS} WHERE principal_id IN (SELECT id FROM identities WHERE owner_id=?) AND parent_id IS NULL ORDER BY issued_at DESC"))?;
            let mut items = Vec::new();
            for row in statement.query_map([owner], metadata)? {
                let c = row?;
                // Do not reveal project names outside the signing credential's scope.
                if !can_manage(a, &c) {
                    continue;
                }
                let mut info = json!(c);
                let client: Option<Option<String>> = db
                    .query_row(
                        "SELECT client FROM delegations WHERE grant_id=?",
                        [&c.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                info["managed"] = json!(client.is_some());
                info["client"] = json!(client.flatten());
                items.push(info);
            }
            Ok(
                json!({"can_end_sessions":can_end_sessions,"oauth":oauth,"owner":identities::get(db,owner)?,"agents":agents,"credentials":items,"policy":limits,
                "enabled":a.can_write()&&(limits.self_service||a.admin()),"access":a,"authority_expires_at":if current.kind=="oidc"{None}else{current.expires_at}}),
            )
        }
        Manage::SignOutEverywhere => {
            ensure!(can_end_sessions, Forbidden);
            // Preserve local recovery credentials. Sign out all browser/child
            // sessions and revoke all agent grants, including older ones.
            db.execute(
                "UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL
              WHERE revoked_at IS NULL AND ((principal_id=?1 AND (oidc OR parent_id IS NOT NULL))
                OR principal_id IN (SELECT id FROM identities WHERE owner_id=?1))",
                [owner],
            )?;
            Ok(json!({"signed_out":true}))
        }
        Manage::RegisterAgent { name, instance } => {
            ensure!(
                a.can_write() && (limits.self_service || a.admin()),
                Forbidden
            );
            Ok(json!(identities::save(
                db,
                SaveIdentity {
                    id: None,
                    expected_revision: None,
                    name,
                    instance: Some(instance),
                    owner_id: Some(owner.clone()),
                    active: true
                }
            )?))
        }
        Manage::IssueAgent {
            principal_id,
            name,
            projects,
            write,
            expires_at,
        } => approve(
            db,
            current,
            a,
            Approval {
                principal: principal_id,
                name,
                projects,
                write,
                expires: expires_at,
            },
            None,
        ),
        Manage::RevokeAgent { ref id } | Manage::RotateAgent { ref id } => {
            let c = credential(db, id).map_err(|_| Forbidden)?;
            owned(db, a, &c.principal_id)?;
            ensure!(
                a.can_write() && c.kind == "token" && can_manage(a, &c),
                Forbidden
            );
            if matches!(op, Manage::RevokeAgent { .. }) {
                return revoke(db, id);
            }
            ensure!(
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM delegations WHERE grant_id=? AND client IS NULL)",
                    [id],
                    |r| r.get::<_, bool>(0)
                )?,
                Forbidden
            );
            effective(db, &c)?;
            revoke(db, id)?;
            approve(
                db,
                current,
                a,
                Approval {
                    principal: c.principal_id,
                    name: c.name,
                    projects: c.projects.context("Missing projects")?,
                    write: c.write,
                    expires: c.expires_at.context("No expiration")?,
                },
                None,
            )
        }
        _ => bail!(Forbidden),
    }
}
fn can_manage(a: &Access, c: &Credential) -> bool {
    a.projects.is_none()
        || c.projects
            .as_ref()
            .is_some_and(|s| s.iter().all(|p| a.can_read(p)))
}
