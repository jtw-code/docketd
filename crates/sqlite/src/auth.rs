//! Installation-local credentials. Raw secrets enter only the digest function
//! and the one-time response to issuance. Metadata reads never select a digest.
use super::{identities, SqliteStore};
use anyhow::{bail, ensure, Context, Result};
use docketed_core::{
    model::{Actor, Identity, SaveIdentity},
    required, Caller,
};
use docketed_storage::auth::{Access, AuthStore, Forbidden, Manage, OidcLogin, Role};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[path = "oidc.rs"]
mod oidc;
#[path = "renewal.rs"]
mod renewal;

#[path = "delegation.rs"]
mod delegation;
#[path = "oauth.rs"]
mod oauth;
const INVALID: &str = "Invalid or expired credential";
const COLUMNS:&str = "SELECT id,principal_id,name,projects,writable,issued_at,expires_at,last_used_at,revoked_at,parent_id,oidc FROM auth_credentials";

#[derive(Serialize)]
struct Credential {
    id: String,
    principal_id: String,
    name: String,
    projects: Option<Vec<String>>,
    write: bool,
    issued_at: i64,
    expires_at: Option<i64>,
    last_used_at: Option<i64>,
    revoked_at: Option<i64>,
    parent_id: Option<String>,
    kind: &'static str,
}

#[derive(Serialize)]
struct Grant {
    user_id: String,
    role: Role,
    projects: Option<Vec<String>>,
    create_projects: bool,
}

fn random_hex<const N: usize>() -> Result<String> {
    use std::fmt::Write;
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Secure randomness unavailable"))?;
    let mut value = String::with_capacity(2 * N);
    for byte in bytes {
        write!(value, "{byte:02x}")?;
    }
    Ok(value)
}

fn digest(secret: &str) -> Result<Vec<u8>> {
    ensure!(
        secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit()),
        INVALID
    );
    Ok(Sha256::digest(secret.as_bytes()).to_vec())
}

fn now(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT unixepoch()", [], |r| r.get(0))?)
}

fn scope(row: &Row, index: usize) -> rusqlite::Result<Option<Vec<String>>> {
    row.get::<_, Option<String>>(index)?
        .map(|raw| serde_json::from_str(&raw))
        .transpose()
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })
}

fn grant(row: &Row) -> rusqlite::Result<Grant> {
    let role = match row.get::<_, String>(1)?.as_str() {
        "admin" => Role::Admin,
        "member" => Role::Member,
        _ => Role::Viewer,
    };
    Ok(Grant {
        user_id: row.get(0)?,
        role,
        projects: scope(row, 2)?,
        create_projects: row.get(3)?,
    })
}
fn grants(db: &Connection) -> Result<Vec<Grant>> {
    super::all(
        db,
        "SELECT user_id,role,projects,create_projects FROM auth_grants ORDER BY user_id",
        grant,
    )
}
fn grant_for(db: &Connection, owner: &str) -> Result<Grant> {
    db.query_row(
        "SELECT user_id,role,projects,create_projects FROM auth_grants WHERE user_id=?",
        [owner],
        grant,
    )
    .optional()?
    .context("Owner requires a grant")
}

fn metadata(r: &Row) -> rusqlite::Result<Credential> {
    let parent_id = r.get::<_, Option<String>>(9)?;
    Ok(Credential {
        id: r.get(0)?,
        principal_id: r.get(1)?,
        name: r.get(2)?,
        projects: scope(r, 3)?,
        write: r.get(4)?,
        issued_at: r.get(5)?,
        expires_at: r.get(6)?,
        last_used_at: r.get(7)?,
        revoked_at: r.get(8)?,
        kind: if r.get::<_, bool>(10)? {
            "oidc"
        } else if parent_id.is_some() {
            "session"
        } else {
            "token"
        },
        parent_id,
    })
}

fn credential(db: &Connection, id: &str) -> Result<Credential> {
    db.query_row(&format!("{COLUMNS} WHERE id=?"), [id], metadata)
        .optional()?
        .context(INVALID)
}

fn validate_scope(db: &Connection, projects: &mut Option<Vec<String>>) -> Result<()> {
    if let Some(projects) = projects {
        projects.sort_unstable();
        projects.dedup();
        let mut stmt = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM projects WHERE prefix=?)")?;
        for project in projects {
            ensure!(
                stmt.query_row([project.as_str()], |r| r.get::<_, bool>(0))?,
                "Unknown project"
            );
        }
    }
    Ok(())
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::Member => "member",
        Role::Viewer => "viewer",
    }
}

fn set_grant(db: &Connection, mut g: Grant) -> Result<Grant> {
    let user = identities::get(db, &g.user_id)?;
    ensure!(
        user.owner_id.is_none() && user.id != Caller::DEFAULT_OWNER,
        "Only registered people can hold grants"
    );
    validate_scope(db, &mut g.projects)?;
    let role = role_name(g.role);
    db.execute("INSERT INTO auth_grants(user_id,role,projects,create_projects) VALUES(?,?,?,?)
       ON CONFLICT(user_id) DO UPDATE SET role=excluded.role,projects=excluded.projects,create_projects=excluded.create_projects",
       params![g.user_id,role,g.projects.as_ref().map(serde_json::to_string).transpose()?,g.create_projects])?;
    delegation::narrow(db, &g)?;
    Ok(g)
}

fn effective(db: &Connection, c: &Credential) -> Result<Access> {
    let time = now(db)?;
    ensure!(
        c.revoked_at.is_none() && c.expires_at.is_none_or(|t| t > time),
        INVALID
    );
    if let Some(parent_id) = &c.parent_id {
        let parent = credential(db, parent_id)?;
        ensure!(
            parent.parent_id.is_none()
                && parent.principal_id == c.principal_id
                && parent.revoked_at.is_none()
                && parent.expires_at.is_none_or(|t| t > time)
                && parent.projects == c.projects
                && parent.write == c.write,
            INVALID
        );
    }
    let principal = identities::require_active(db, &c.principal_id)?;
    let agent = principal.owner_id.is_some();
    let owner_id = principal.owner_id.unwrap_or_else(|| principal.id.clone());
    let g = grant_for(db, &owner_id)?;
    let expires_at = oidc::check(db, c, &g, agent, time)?;
    let projects = match (g.projects, &c.projects) {
        (Some(mut allowed), Some(requested)) => {
            allowed.retain(|p| requested.binary_search(p).is_ok());
            Some(allowed)
        }
        (owner, None) => owner,
        (None, scope) => scope.clone(),
    };
    let write = c.write && g.role != Role::Viewer;
    let role = if !write {
        Role::Viewer
    } else if g.role == Role::Admin && !agent && projects.is_none() {
        Role::Admin
    } else {
        Role::Member
    };
    use docketed_storage::auth::ApprovalInfo;
    let approval = if agent {
        db.query_row(
            "SELECT grant_id,expires_at,client IS NOT NULL FROM delegations
             JOIN auth_credentials ON id=grant_id WHERE grant_id=?",
            [c.parent_id.as_ref().unwrap_or(&c.id)],
            |r| {
                Ok(ApprovalInfo {
                    id: r.get(0)?,
                    expires_at: r.get(1)?,
                    renewable: r.get(2)?,
                })
            },
        )
        .optional()?
    } else if c.kind == "oidc" {
        db.query_row(
            "SELECT deadline FROM oidc_devices WHERE credential=?",
            [&c.id],
            |r| {
                Ok(ApprovalInfo {
                    id: c.id.clone(),
                    expires_at: r.get(0)?,
                    renewable: true,
                })
            },
        )
        .optional()?
    } else {
        None
    };
    Ok(Access {
        mcp_only: agent && approval.as_ref().is_some_and(|p| p.renewable),
        approval,
        request_id: None,
        actor: Actor {
            id: principal.id,
            owner_id,
            origin: if agent { Caller::Agent } else { Caller::Human },
        },
        role,
        write,
        create_projects: write && !agent && projects.is_none() && g.create_projects,
        projects,
        credential_id: Some(c.id.clone()),
        expires_at,
    })
}

pub(super) fn recheck(db: &Connection, access: &Access) -> Result<()> {
    let Some(id) = access.credential_id.as_ref() else {
        ensure!(!enrolled(db)?, docketed_storage::auth::Forbidden);
        return Ok(());
    };
    let current = effective(db, &credential(db, id)?)?;
    ensure!(
        access.actor.id == current.actor.id
            && access.actor.owner_id == current.actor.owner_id
            && access.actor.origin == current.actor.origin
            && access.role == current.role
            && access.write == current.write
            && access.create_projects == current.create_projects
            && access.projects == current.projects
            // A successful membership poll or device renewal can extend
            // the lease while an operation or event subscription is live.
            && (access.expires_at == current.expires_at ||
                matches!((access.expires_at,current.expires_at),(Some(old),Some(new)) if new > old)),
        "Permissions changed. Authenticate again."
    );
    Ok(())
}

pub(super) fn identity_edit(db: &Connection, access: &Access, input: &SaveIdentity) -> Result<()> {
    if oidc::bound(db, &access.actor.owner_id)? {
        // An SSO administrator must never deactivate or change a recovery
        // principal, even when local logins have been temporarily disabled.
        if let Some(id) = input.id.as_deref().or(input.owner_id.as_deref()) {
            oidc::check_target(db, id)?;
        }
    }
    Ok(())
}

pub(super) fn visible_users(
    db: &Connection,
    scope: &[String],
    owner: &str,
) -> Result<Vec<Identity>> {
    let mut visible = BTreeSet::from([owner.to_owned()]);
    if !scope.is_empty() {
        let projects: BTreeSet<_> = scope.iter().collect();
        for g in grants(db)? {
            if g.projects
                .as_ref()
                .is_none_or(|allowed| allowed.iter().any(|p| projects.contains(p)))
            {
                visible.insert(g.user_id);
            }
        }
    }
    Ok(identities::list(db)?
        .into_iter()
        .filter(|i| {
            i.id == Caller::DEFAULT_OWNER || visible.contains(i.owner_id.as_ref().unwrap_or(&i.id))
        })
        .collect())
}

fn authenticate(db: &Connection, secret: &str) -> Result<(Credential, Access)> {
    let c = db
        .query_row(
            &format!("{COLUMNS} WHERE digest=?"),
            [digest(secret)?],
            metadata,
        )
        .optional()?
        .context(INVALID)?;
    let access = effective(db, &c).map_err(|err| {
        if err.is::<docketed_storage::auth::MembershipUnavailable>() {
            err
        } else {
            anyhow::anyhow!(INVALID)
        }
    })?;
    db.execute(
        "UPDATE auth_credentials SET last_used_at=unixepoch()
        WHERE id=? AND last_used_at IS NOT unixepoch()",
        [&c.id],
    )?;
    if access.mcp_only {
        db.execute("UPDATE auth_credentials SET last_used_at=unixepoch() WHERE id=? AND last_used_at IS NOT unixepoch()",[&c.parent_id])?;
    }
    Ok((c, access))
}

struct Issue<'a> {
    principal_id: &'a str,
    name: &'a str,
    projects: Option<Vec<String>>,
    write: bool,
    expires_at: Option<i64>,
    parent_id: Option<&'a str>,
    oidc: bool,
}

fn insert(db: &Connection, mut request: Issue<'_>, secret: &str) -> Result<Credential> {
    let name = request.name.trim();
    ensure!(
        required(name, 100),
        "A credential name of 1–100 bytes is required"
    );
    ensure!(
        request.principal_id != Caller::DEFAULT_OWNER,
        "Choose a registered person or agent"
    );
    let actor = identities::require_active(db, request.principal_id)?;
    grant_for(db, actor.owner_id.as_deref().unwrap_or(&actor.id))?;
    validate_scope(db, &mut request.projects)?;
    let id = random_hex::<16>()?;
    db.execute("INSERT INTO auth_credentials(id,principal_id,name,digest,projects,writable,expires_at,parent_id,oidc)
        VALUES(?,?,?,?,?,?,?,?,?)",params![
            id,actor.id,name,digest(secret)?,request.projects.as_ref().map(serde_json::to_string).transpose()?,
            request.write,request.expires_at,request.parent_id,request.oidc])?;
    credential(db, &id)
}

fn issue(db: &Connection, request: Issue<'_>) -> Result<Value> {
    let secret = random_hex::<32>()?;
    let mut response = json!(insert(db, request, &secret)?);
    response["secret"] = Value::String(secret);
    Ok(response)
}

fn revoke(db: &Connection, id: &str) -> Result<Value> {
    let changed = db.execute(
        "UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL
        WHERE (id=?1 OR parent_id=?1) AND revoked_at IS NULL",
        [id],
    )?;
    ensure!(changed > 0, "Unknown or revoked credential");
    Ok(json!({"revoked":id}))
}

fn session(db: &Connection, parent: &Credential) -> Result<Value> {
    ensure!(parent.kind == "token", "A session requires a token");
    let deadline = now(db)?.saturating_add(delegation::policy(db)?.access_seconds);
    let expires_at = effective(db, parent)?.expires_at;
    issue(
        db,
        Issue {
            principal_id: &parent.principal_id,
            name: &parent.name,
            projects: parent.projects.clone(),
            write: parent.write,
            expires_at: Some(expires_at.map_or(deadline, |t| t.min(deadline))),
            parent_id: Some(&parent.id),
            oidc: false,
        },
    )
}

fn manage(db: &Connection, current: &Credential, access: &Access, op: Manage) -> Result<Value> {
    match op {
        Manage::InspectConnection { .. } | Manage::ApproveConnection { .. } => {
            return oauth::consent(db, current, access, op)
        }
        Manage::MyAgents
        | Manage::VerifyConnection { .. }
        | Manage::RegisterAgent { .. }
        | Manage::IssueAgent { .. }
        | Manage::RotateAgent { .. }
        | Manage::RevokeAgent { .. }
        | Manage::SetAccessPolicy { .. }
        | Manage::SignOutEverywhere => return delegation::manage_owner(db, current, access, op),
        Manage::Whoami => return Ok(json!(access)),
        Manage::StartSession => return session(db, current),
        Manage::RenewSession => {
            let parent = credential(
                db,
                current.parent_id.as_deref().context("Expected a session")?,
            )?;
            revoke(db, &current.id)?;
            return session(db, &parent);
        }
        Manage::SignOut => {
            ensure!(current.kind != "token", "Expected a session");
            return revoke(db, &current.id);
        }
        _ => ensure!(access.admin(), docketed_storage::auth::Forbidden),
    }
    let result = match op {
        Manage::SearchAudit { filter } | Manage::ExportAudit { filter } => {
            return super::audit::search(db, filter)
        }
        Manage::SetAuditRetention { days } => return super::audit::retention(db, days),
        Manage::ListCredentials => {
            // List one logical grant per OAuth connection. Expired access
            // tokens are short-lived children of that grant.
            let credentials = super::all(
                db,
                &format!(
                    "{COLUMNS} WHERE parent_id IS NULL OR parent_id NOT IN
                    (SELECT grant_id FROM delegations WHERE client IS NOT NULL)
                    ORDER BY issued_at,id"
                ),
                metadata,
            )?;
            let delegated: BTreeSet<String> =
                super::all(db, "SELECT grant_id FROM delegations", |r| r.get(0))?
                    .into_iter()
                    .collect();
            let mut items = Vec::new();
            for c in credentials {
                let mut row = json!(c);
                if delegated.contains(&c.id) {
                    row["managed"] = json!(true);
                }
                items.push(row);
            }
            return Ok(Value::Array(items));
        }
        Manage::ListGrants => return Ok(json!(grants(db)?)),
        Manage::SetGrant {
            user_id,
            role,
            projects,
            create_projects,
        } => {
            oidc::grant_allowed(db, current, &user_id, role)?;
            json!(set_grant(
                db,
                Grant {
                    user_id,
                    role,
                    projects,
                    create_projects
                }
            )?)
        }
        Manage::Issue {
            principal_id,
            name,
            projects,
            write,
            expires_at,
        } => {
            oidc::issue_allowed(db, current, &principal_id)?;
            let time = now(db)?;
            ensure!(
                expires_at > time && expires_at <= delegation::deadline(db, &principal_id, time)?,
                "Choose an expiry within workspace policy"
            );
            issue(
                db,
                Issue {
                    principal_id: &principal_id,
                    name: &name,
                    projects,
                    write,
                    expires_at: Some(expires_at),
                    parent_id: None,
                    oidc: false,
                },
            )?
        }
        Manage::Rotate { id } => {
            let original = credential(db, &id)?;
            ensure!(original.kind == "token", "Rotate a token, not a session");
            oidc::issue_allowed(db, current, &original.principal_id)?;
            effective(db, &original)?;
            ensure!(
                !delegation::managed(db, &id)?,
                "Use My agents to replace an owner-managed grant"
            );
            // A new public ID also invalidates in-flight requests for the old ID.
            revoke(db, &id)?;
            issue(
                db,
                Issue {
                    principal_id: &original.principal_id,
                    name: &original.name,
                    projects: original.projects,
                    write: original.write,
                    expires_at: original.expires_at,
                    parent_id: None,
                    oidc: false,
                },
            )?
        }
        Manage::Revoke { id } => {
            if current.kind == "oidc" {
                oidc::check_target(db, &credential(db, &id)?.principal_id)?;
            }
            revoke(db, &id)?
        }
        _ => bail!("Invalid management action"),
    };
    ensure!(
        db.query_row("SELECT EXISTS(SELECT 1 FROM auth_admins)", [], |r| r
            .get::<_, bool>(0))?,
        "At least one active administrator must retain an unrestricted writable token"
    );
    Ok(result)
}

fn enrolled(db: &Connection) -> Result<bool> {
    Ok(
        db.query_row("SELECT EXISTS(SELECT 1 FROM auth_credentials)", [], |r| {
            r.get(0)
        })?,
    )
}

impl SqliteStore {
    fn auth_transaction<T>(&self, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut db = self.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = run(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}

impl AuthStore for SqliteStore {
    fn oauth(&self, op: docketed_storage::auth::OAuth) -> Result<Value> {
        self.auth_transaction(|db| oauth::run(db, op))
    }
    fn oidc_sync(&self, op: docketed_storage::auth::SyncAction) -> Result<()> {
        self.auth_transaction(|db| renewal::sync(db, op))
    }
    fn oidc_jobs(&self, devices: bool) -> Result<Vec<docketed_storage::auth::SyncJob>> {
        self.auth_transaction(|db| renewal::jobs(db, devices))
    }
    fn configure_oidc(&self, issuer: Option<&str>, enforced: bool) -> Result<()> {
        self.auth_transaction(|db| oidc::configure(db, issuer, enforced, None, 0))
    }
    fn oidc_login(&self, login: OidcLogin, request_id: Option<u128>) -> Result<Value> {
        self.auth_transaction(|db| oidc::login(db, login, request_id))?
    }
    fn revalidate(&self, access: &Access) -> Result<()> {
        let conn = self.connection()?;
        if access.credential_id.is_none() {
            ensure!(!enrolled(&conn)?, INVALID);
        }
        recheck(&conn, access)
    }
    fn enrolled(&self) -> Result<bool> {
        enrolled(&*self.connection()?)
    }

    fn enroll(&self, name: &str, secret: &str) -> Result<()> {
        self.auth_transaction(|db| {
            ensure!(!enrolled(db)?, "This installation is already enrolled");
            let user = identities::save(
                db,
                SaveIdentity {
                    id: None,
                    expected_revision: None,
                    name: name.into(),
                    owner_id: None,
                    instance: None,
                    active: true,
                },
            )?;
            set_grant(
                db,
                Grant {
                    user_id: user.id.clone(),
                    role: Role::Admin,
                    projects: None,
                    create_projects: true,
                },
            )?;
            insert(
                db,
                Issue {
                    principal_id: &user.id,
                    name: "Initial administrator",
                    projects: None,
                    write: true,
                    expires_at: None,
                    parent_id: None,
                    oidc: false,
                },
                secret,
            )?;
            super::audit::append(db, None, None, "enroll", Some(&user.id), "ok")?;
            Ok(())
        })
    }

    fn authenticate_request(&self, secret: &str, request_id: Option<u128>) -> Result<Access> {
        self.auth_transaction(|db| {
            let result = authenticate(db, secret).map(|(_, mut access)| {
                access.request_id = request_id;
                access
            });
            super::audit::append(
                db,
                result.as_ref().ok(),
                request_id,
                "authenticate",
                None,
                if result.is_ok() { "ok" } else { "denied" },
            )?;
            Ok(result)
        })?
    }

    fn manage_request(&self, secret: &str, op: Manage, request_id: Option<u128>) -> Result<Value> {
        let mut db = self.connection()?;
        let mut tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (action, resource) = super::audit::management(&op);
        let (current, access) = match authenticate(&tx, secret) {
            Ok(current) => current,
            Err(error) => {
                super::audit::append(&tx, None, request_id, "authenticate", None, "denied")?;
                tx.commit()?;
                return Err(error);
            }
        };
        // Preserve the record of a denial while rolling back every partial
        // credential change, including failed last-administrator checks.
        let scope = tx.savepoint()?;
        let result = manage(&scope, &current, &access, op);
        if result.is_ok() {
            scope.commit()?;
        } else {
            scope.finish()?;
        }
        let id = resource
            .as_deref()
            .or_else(|| result.as_ref().ok()?.get("id")?.as_str());
        super::audit::append(
            &tx,
            Some(&access),
            request_id,
            action,
            id,
            docketed_storage::audit::Activity::cause(result.as_ref().err()),
        )?;
        tx.commit()?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use docketed_storage::ArchiveStore;
    use std::path::Path;

    include!("oidc_tests.rs");
    include!("delegation_tests.rs");

    const BOOTSTRAP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn setup() -> Result<(SqliteStore, Access)> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        store
            .connection()?
            .execute_batch("INSERT INTO projects VALUES ('APP','App',0),('DOC','Docs',0)")?;
        store.enroll("Alex", BOOTSTRAP)?;
        let access = store.authenticate(BOOTSTRAP)?;
        Ok((store, access))
    }

    fn add(store: &SqliteStore, name: &str, owner: Option<&str>) -> Result<String> {
        Ok(identities::save(
            &*store.connection()?,
            SaveIdentity {
                id: None,
                expected_revision: None,
                name: name.into(),
                owner_id: owner.map(str::to_owned),
                active: true,
                instance: None,
            },
        )?
        .id)
    }
    fn projects(projects: &[&str]) -> Option<Vec<String>> {
        Some(projects.iter().map(|p| p.to_string()).collect())
    }
    fn set(
        store: &SqliteStore,
        id: &str,
        role: Role,
        projects: Option<Vec<String>>,
    ) -> Result<Value> {
        store.manage(
            BOOTSTRAP,
            Manage::SetGrant {
                user_id: id.into(),
                role,
                projects,
                create_projects: true,
            },
        )
    }
    fn token(
        store: &SqliteStore,
        id: &str,
        projects: Option<Vec<String>>,
        write: bool,
    ) -> Result<Value> {
        let expires_at = now(&*store.connection()?)? + 7200;
        store.manage(
            BOOTSTRAP,
            Manage::Issue {
                principal_id: id.into(),
                name: "Worker".into(),
                projects,
                write,
                expires_at,
            },
        )
    }
    fn secret(result: &Value) -> &str {
        result["secret"].as_str().unwrap()
    }
    fn id(result: &Value) -> String {
        result["id"].as_str().unwrap().to_owned()
    }
    fn disable(store: &SqliteStore, id: &str) -> Result<()> {
        store
            .connection()?
            .execute("UPDATE identities SET active=0 WHERE id=?", [id])?;
        Ok(())
    }

    #[test]
    fn enrollment_is_atomic_and_metadata_and_backups_exclude_secrets() -> Result<()> {
        let store = SqliteStore::open(Path::new(":memory:"))?;
        assert!(store.enroll("Alex", "invalid").is_err());
        assert!(!store.enrolled()?);
        assert_eq!(store.export()?.identities.len(), 1);
        store.enroll("Alex", BOOTSTRAP)?;
        assert!(store.enroll("Other", &random_hex::<32>()?).is_err());
        let admin = store.authenticate(BOOTSTRAP)?;
        let token = token(&store, &admin.actor.id, None, true)?;
        assert_eq!(secret(&token).len(), 64);
        assert!(!secret(&token).contains(&id(&token)));
        let who = store.manage(secret(&token), Manage::Whoami)?;
        assert_eq!(who["actor"]["id"], admin.actor.id);
        let metadata = store.manage(BOOTSTRAP, Manage::ListCredentials)?;
        assert_eq!(metadata.as_array().unwrap().len(), 2);
        for row in metadata.as_array().unwrap() {
            assert!(row["last_used_at"].is_i64());
            assert!(row.get("secret").is_none() && row.get("digest").is_none());
        }
        let hash: Vec<u8> = store.connection()?.query_row(
            "SELECT digest FROM auth_credentials WHERE id=?",
            [id(&token)],
            |r| r.get(0),
        )?;
        assert_eq!(hash, digest(secret(&token))?);
        let archive = store.export()?;
        for data in [json!(archive), metadata, who] {
            let text = data.to_string();
            assert!(!text.contains(BOOTSTRAP) && !text.contains(secret(&token)));
        }
        let copy = SqliteStore::open(Path::new(":memory:"))?;
        copy.restore(archive)?;
        assert!(!copy.enrolled()?);
        assert!(copy.authenticate(secret(&token)).is_err());
        assert!(copy.authenticate(BOOTSTRAP).is_err());
        Ok(())
    }

    #[test]
    fn only_unrestricted_human_admins_manage_and_last_admin_is_protected() -> Result<()> {
        let (store, admin) = setup()?;
        let alice = &admin.actor.id;
        let agent = add(&store, "Codex", Some(alice))?;
        assert!(set(&store, &agent, Role::Admin, None).is_err());
        assert!(set(&store, Caller::DEFAULT_OWNER, Role::Admin, None).is_err());
        assert!(token(&store, alice, projects(&["UNKNOWN"]), true).is_err());
        for restricted in [
            token(&store, &agent, None, true)?,
            token(&store, alice, None, false)?,
            token(&store, alice, projects(&["APP"]), true)?,
        ] {
            let access = store.authenticate(secret(&restricted))?;
            assert!(!access.admin() && !access.create_projects);
            assert!(store
                .manage(secret(&restricted), Manage::ListGrants)
                .is_err());
            assert!(store
                .manage(secret(&restricted), Manage::ListCredentials)
                .is_err());
        }
        let session = store.manage(BOOTSTRAP, Manage::StartSession)?;
        assert!(disable(&store, alice).is_err());
        assert!(set(&store, alice, Role::Viewer, None).is_err());
        assert!(set(&store, alice, Role::Admin, projects(&["APP"])).is_err());
        assert!(store
            .manage(
                BOOTSTRAP,
                Manage::Revoke {
                    id: admin.credential_id.clone().unwrap()
                }
            )
            .is_err());
        assert!(store.authenticate(secret(&session))?.admin());
        let other = add(&store, "Other", None)?;
        set(&store, &other, Role::Admin, None)?;
        assert!(disable(&store, alice).is_err());
        let other_admin = token(&store, &other, None, true)?;
        disable(&store, alice)?;
        assert!(store.authenticate(BOOTSTRAP).is_err());
        assert!(store.authenticate(secret(&session)).is_err());
        assert!(store.authenticate(secret(&other_admin))?.admin());
        Ok(())
    }

    #[test]
    fn owner_and_token_scopes_intersect_and_demotion_applies_immediately() -> Result<()> {
        let (store, admin) = setup()?;
        let owner = add(&store, "Owner", None)?;
        let agent = add(&store, "Codex", Some(&owner))?;
        let colleague = add(&store, "Colleague", None)?;
        let outsider = add(&store, "Outsider", None)?;
        assert!(token(&store, &agent, None, true).is_err());
        set(&store, &owner, Role::Member, projects(&["APP"]))?;
        set(&store, &colleague, Role::Viewer, projects(&["APP"]))?;
        set(&store, &outsider, Role::Member, projects(&["DOC"]))?;
        let service = token(&store, &agent, projects(&["DOC", "APP"]), true)?;
        let key = secret(&service);
        let access = store.authenticate(key)?;
        assert_eq!(access.projects, projects(&["APP"]));
        assert!(access.can_write() && !access.create_projects);
        assert_eq!(access.actor.origin, Caller::Agent);
        assert_eq!(access.actor.owner_id, owner);
        let visible = visible_users(&*store.connection()?, &["APP".into()], &owner)?;
        for id in [&owner, &agent, &colleague, &admin.actor.id] {
            assert!(visible.iter().any(|i| &i.id == id));
        }
        assert!(!visible.iter().any(|i| i.id == outsider));
        assert!(visible.iter().any(|i| i.id == Caller::DEFAULT_OWNER));
        let denied = token(&store, &agent, projects(&["DOC"]), true)?;
        assert_eq!(store.authenticate(secret(&denied))?.projects, Some(vec![]));
        let session = store.manage(key, Manage::StartSession)?;
        set(&store, &owner, Role::Viewer, projects(&["DOC"]))?;
        assert!(recheck(&*store.connection()?, &access).is_err());
        for key in [key, secret(&session)] {
            let current = store.authenticate(key)?;
            assert_eq!(current.projects, projects(&["DOC"]));
            assert!(!current.can_write());
        }
        disable(&store, &owner)?;
        store
            .connection()?
            .execute("UPDATE identities SET active=1 WHERE id=?", [&owner])?;
        assert!(store.authenticate(key).is_err());
        assert!(store.authenticate(secret(&session)).is_err());
        Ok(())
    }

    #[test]
    fn sessions_rotate_sign_out_and_expire_with_parent() -> Result<()> {
        let (store, admin) = setup()?;
        let token = token(&store, &admin.actor.id, None, true)?;
        let key = secret(&token);
        let before = store.authenticate(key)?;
        let first = store.manage(key, Manage::StartSession)?;
        assert!(first["expires_at"].as_i64().unwrap() <= now(&*store.connection()?)? + 300);
        assert!(store.manage(secret(&first), Manage::StartSession).is_err());
        let renewed = store.manage(secret(&first), Manage::RenewSession)?;
        assert!(store.authenticate(secret(&first)).is_err());
        store.manage(secret(&renewed), Manage::SignOut)?;
        assert!(store.authenticate(secret(&renewed)).is_err());
        assert!(store.manage(key, Manage::SignOut).is_err());
        let active = store.manage(key, Manage::StartSession)?;
        let replacement = store.manage(BOOTSTRAP, Manage::Rotate { id: id(&token) })?;
        assert_ne!(id(&token), id(&replacement));
        assert!(store.authenticate(key).is_err());
        assert!(store.authenticate(secret(&active)).is_err());
        assert!(recheck(&*store.connection()?, &before).is_err());
        let current = store.manage(secret(&replacement), Manage::StartSession)?;
        store.connection()?.execute(
            "UPDATE auth_credentials SET expires_at=unixepoch()-1 WHERE id=?",
            [id(&replacement)],
        )?;
        assert!(store.authenticate(secret(&replacement)).is_err());
        assert!(store.authenticate(secret(&current)).is_err());
        assert!(store
            .manage(secret(&current), Manage::RenewSession)
            .is_err());
        Ok(())
    }
}
