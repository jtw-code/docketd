//! Private, installation-local history. Never serialize arbitrary request
//! fields, error messages, display names or file paths into these records.
use super::SqliteStore;
use anyhow::{ensure, Result};
use docketed_storage::{
    audit::{Activity, AuditFilter},
    auth::{Access, Manage},
};
use rusqlite::{named_params, params, Connection};
use serde_json::{json, Value};

fn identifier(s: &str) -> bool {
    let prefix =
        |p: &str| !p.is_empty() && p.len() <= 12 && p.bytes().all(|c| c.is_ascii_uppercase());
    prefix(s)
        || (s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        || s.split_once('-').is_some_and(|(p, n)| {
            prefix(p) && !n.is_empty() && n.len() <= 19 && n.bytes().all(|c| c.is_ascii_digit())
        })
}

fn cleanup(db: &Connection) -> Result<()> {
    if db.execute(
        "UPDATE audit_policy SET next_cleanup=unixepoch()+3600 WHERE next_cleanup<=unixepoch()",
        [],
    )? > 0
    {
        db.execute("DELETE FROM audit_events WHERE timestamp < unixepoch() - 86400*(SELECT days FROM audit_policy)",[])?;
    }
    Ok(())
}

pub(super) fn append(
    db: &Connection,
    access: Option<&Access>,
    request_id: Option<u128>,
    action: &'static str,
    resource: Option<&str>,
    outcome: &'static str,
) -> Result<()> {
    cleanup(db)?;
    let actor = access.map(|a| a.actor.id.as_str());
    let owner = access.map(|a| a.actor.owner_id.as_str());
    let credential = access.and_then(|a| a.credential_id.as_deref());
    let request_id = request_id
        .or_else(|| access.and_then(|a| a.request_id))
        .map(|id| format!("{id:032x}"));
    db.execute("INSERT INTO audit_events(request_id,actor_id,owner_id,credential_id,action,resource,outcome)
        VALUES(coalesce(?1,lower(hex(randomblob(16)))),?2,?3,?4,?5,?6,?7)",
        params![request_id,actor,owner,credential,action,resource.filter(|s|identifier(s)),outcome])?;
    Ok(())
}

pub(super) fn write(
    db: &Connection,
    access: &Access,
    activity: &Activity,
    result: &Value,
    outcome: &'static str,
) -> Result<()> {
    if access.request_id.is_some() {
        let id = result["id"].as_str().or(activity.resource.as_deref());
        append(db, Some(access), None, activity.action, id, outcome)?;
    }
    Ok(())
}

pub(super) fn management(op: &Manage) -> (&'static str, Option<String>) {
    use Manage::*;
    let (action, resource): (_, Option<&str>) = match op {
        InspectConnection { .. } => ("inspect_connection", None),
        ApproveConnection { principal_id, .. } => ("approve_connection", Some(principal_id)),
        MyAgents => ("my_agents", None),
        VerifyConnection { id, .. } => ("verify_connection", Some(id)),
        RegisterAgent { .. } => ("register_agent", None),
        IssueAgent { principal_id, .. } => ("issue_agent", Some(principal_id)),
        RotateAgent { id } => ("rotate_agent", Some(id)),
        RevokeAgent { id } => ("revoke_agent", Some(id)),
        SignOutEverywhere => ("sign_out_everywhere", None),
        SetAccessPolicy { .. } => ("set_access_policy", None),
        Whoami => ("whoami", None),
        ListGrants => ("list_grants", None),
        ListCredentials => ("list_credentials", None),
        SetGrant { user_id, .. } => ("set_grant", Some(user_id)),
        Issue { principal_id, .. } => ("issue", Some(principal_id)),
        Rotate { id } => ("rotate", Some(id)),
        Revoke { id } => ("revoke", Some(id)),
        StartSession => ("start_session", None),
        RenewSession => ("renew_session", None),
        SignOut => ("sign_out", None),
        SearchAudit { .. } => ("search_audit", None),
        ExportAudit { .. } => ("export_audit", None),
        SetAuditRetention { .. } => ("set_audit_retention", None),
    };
    (
        action,
        resource.filter(|s| identifier(s)).map(str::to_owned),
    )
}

pub(super) fn retention(db: &Connection, days: i64) -> Result<Value> {
    ensure!(
        (1..=3650).contains(&days),
        "Choose audit retention between 1 and 3650 days"
    );
    db.execute("UPDATE audit_policy SET days=?,next_cleanup=0", [days])?;
    cleanup(db)?;
    Ok(json!({"retention_days":days}))
}

pub(super) fn search(db: &Connection, f: AuditFilter) -> Result<Value> {
    let limit = f.limit.unwrap_or(100);
    ensure!((1..=500).contains(&limit), "Audit limit must be 1 to 500");
    ensure!(
        f.before.is_none_or(|v| v > 0) && f.since.zip(f.until).is_none_or(|(lo, hi)| lo < hi),
        "Invalid audit range"
    );
    cleanup(db)?;
    let days: i64 = db.query_row("SELECT days FROM audit_policy", [], |r| r.get(0))?;
    let mut stmt = db.prepare(
        "SELECT id,timestamp,request_id,actor_id,owner_id,credential_id,action,resource,outcome
        FROM audit_events WHERE id<coalesce(:before,9223372036854775807)
        AND timestamp>=unixepoch()-86400*:days
        AND (:action IS NULL OR action=:action)
        AND (:identity IS NULL OR actor_id=:identity OR owner_id=:identity)
        AND (:resource IS NULL OR resource=:resource)
        AND (:outcome IS NULL OR outcome=:outcome)
        AND (:since IS NULL OR timestamp>=:since)
        AND (:until IS NULL OR timestamp<:until)
        ORDER BY id DESC LIMIT :limit",
    )?;
    let mut items=stmt.query_map(named_params!{":before":f.before, ":days":days,":action":f.action,":identity":f.identity,":resource":f.resource,":outcome":f.outcome,":since":f.since,":until":f.until,":limit":limit+1},|row| {
        Ok(json!({"id":row.get::<_,i64>(0)?,"timestamp":row.get::<_,i64>(1)?,"request_id":row.get::<_,String>(2)?,
        "actor_id":row.get::<_,Option<String>>(3)?,"owner_id":row.get::<_,Option<String>>(4)?,"credential_id":row.get::<_,Option<String>>(5)?,
        "action":row.get::<_,String>(6)?,"resource":row.get::<_,Option<String>>(7)?,"outcome":row.get::<_,String>(8)?}))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().and_then(|r| r["id"].as_i64())
    } else {
        None
    };
    Ok(json!({"items":items,"next_before":next,"retention_days":days}))
}

impl SqliteStore {
    /// The CLI first validates the schema with open_for_backup. Open the
    /// existing file for recording an export without ever creating a database.
    pub fn record_backup(path: &std::path::Path) -> Result<()> {
        let mut db =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        append(&tx, None, None, "export", None, "ok")?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit_failure_rolls_back_a_mutation_and_restore_starts_fresh() -> Result<()> {
        use docketed_core::{
            model::{Operation, Project},
            Caller,
        };
        use docketed_storage::{ArchiveStore, TransactionalWriter};
        let store = SqliteStore::open(std::path::Path::new(":memory:"))?;
        let mut access = Access::local(Caller::Agent.into());
        access.request_id = Some(42);
        let add = || {
            Operation::AddProject(Project {
                name: "Private project name".into(),
                prefix: "RED".into(),
            })
        };
        store.connection()?.execute_batch("CREATE TRIGGER reject_audit BEFORE INSERT ON audit_events BEGIN SELECT RAISE(ABORT,'unavailable'); END;")?;
        assert!(store.write(add(), &access).is_err());
        store
            .connection()?
            .execute_batch("DROP TRIGGER reject_audit;")?;
        store.write(add(), &access)?;
        let snapshot = store.export()?;
        let page = search(&*store.connection()?, AuditFilter::default())?;
        assert_eq!(page["items"][0]["action"], "export");
        assert_eq!(page["items"][1]["resource"], "RED");
        assert!(!page.to_string().contains("Private project name"));
        let dest = SqliteStore::open(std::path::Path::new(":memory:"))?;
        dest.restore(snapshot)?;
        let page = search(&*dest.connection()?, AuditFilter::default())?;
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["action"], "restore");
        Ok(())
    }
    #[test]
    fn retention_excludes_expired_rows_and_cleans_on_next_event() -> Result<()> {
        let store = SqliteStore::open(std::path::Path::new(":memory:"))?;
        let db = store.connection()?;
        append(&db, None, None, "export", None, "ok")?;
        db.execute("UPDATE audit_events SET timestamp=unixepoch()-2*86400", [])?;
        retention(&db, 1)?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM audit_events", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        append(&db, None, None, "restore", None, "ok")?;
        db.execute("UPDATE audit_events SET timestamp=unixepoch()-2*86400", [])?;
        assert_eq!(search(&db, AuditFilter::default())?["items"], json!([]));
        db.execute("UPDATE audit_policy SET next_cleanup=0", [])?;
        append(&db, None, None, "export", Some("not a valid id"), "ok")?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM audit_events", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert!(search(&db, AuditFilter::default())?["items"][0]["resource"].is_null());
        Ok(())
    }
}
