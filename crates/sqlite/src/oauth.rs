//! All OAuth state transitions are atomic with grant and owner checks.
//! No incoming tool operation can construct these protocol commands.
use super::*;
use docketed_storage::auth::{OAuth, Registration};

fn registration(db: &Connection, client: &str) -> Result<Registration> {
    let raw: String = db.query_row(
        "SELECT registration FROM oauth_clients WHERE client=?",
        [client],
        |r| r.get(0),
    )?;
    Ok(serde_json::from_str(&raw)?)
}

pub(super) fn consent(
    db: &Connection,
    current: &Credential,
    a: &Access,
    op: Manage,
) -> Result<Value> {
    ensure!(a.actor.origin == Caller::Human && a.can_write(), Forbidden);
    let key = match &op {
        Manage::InspectConnection { request } | Manage::ApproveConnection { request, .. } => {
            request
        }
        _ => bail!(Forbidden),
    };
    let client:String=db.query_row("SELECT client FROM oauth_flow WHERE request=? AND deadline>unixepoch() AND grant_id IS NULL",[key],|r|r.get(0)).map_err(|_|Forbidden)?;
    let registered = registration(db, &client)?;
    ensure!(
        registered
            .owner_id
            .as_ref()
            .is_none_or(|id| id == &a.actor.id),
        Forbidden
    );
    if let Manage::ApproveConnection {
        request,
        principal_id,
        name,
        projects,
        write,
        expires_at,
    } = op
    {
        ensure!(
            registered
                .agent_id
                .as_ref()
                .is_none_or(|id| *id == principal_id),
            Forbidden
        );
        let grant = delegation::approve(
            db,
            current,
            a,
            delegation::Approval {
                principal: principal_id,
                name,
                projects,
                write,
                expires: expires_at,
            },
            Some(&client),
        )?;
        db.execute(
            "UPDATE oauth_flow SET grant_id=? WHERE request=?",
            params![grant["id"].as_str(), request],
        )?;
        return Ok(grant);
    }
    Ok(json!(registered))
}

fn exchange(db: &Connection, id: &str) -> Result<Value> {
    let parent = credential(db, id)?;
    let access = effective(db, &parent)?;
    let p = delegation::policy(db)?;
    let time = now(db)?;
    let deadline = time
        .saturating_add(p.access_seconds)
        .min(access.expires_at.context(INVALID)?);
    ensure!(deadline > time, Forbidden);
    let token = issue(
        db,
        Issue {
            principal_id: &parent.principal_id,
            name: &parent.name,
            projects: parent.projects,
            write: parent.write,
            expires_at: Some(deadline),
            parent_id: Some(id),
            oidc: false,
        },
    )?;
    let refresh = random_hex::<32>()?;
    db.execute(
        "INSERT INTO oauth_refresh(digest,grant_id) VALUES(?,?)",
        params![digest(&refresh)?, id],
    )?;
    super::super::audit::append(db, Some(&access), None, "oauth_exchange", Some(id), "ok")?;
    Ok(
        json!({"access_token":token["secret"],"refresh_token":refresh,"expires_in":deadline-time,"token_type":"Bearer","scope":"mcp"}),
    )
}

pub(super) fn run(db: &Connection, op: OAuth) -> Result<Value> {
    match op {
        OAuth::Configure { issuer, clients } => {
            // Discard half-finished browser approvals across restarts. Only
            // grants whose complete registration still matches may survive.
            db.execute("DELETE FROM oauth_flow", [])?;
            let prior = super::super::all(
                db,
                "SELECT client,issuer,registration FROM oauth_clients",
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )?;
            let mut active = std::collections::BTreeMap::new();
            for client in clients {
                ensure!(
                    active
                        .insert(client.client_id.clone(), serde_json::to_string(&client)?)
                        .is_none(),
                    "Duplicate OAuth client"
                );
            }
            for (client, origin, old) in prior {
                if origin != issuer || active.get(&client) != Some(&old) {
                    db.execute("UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL WHERE revoked_at IS NULL AND coalesce(parent_id,id) IN (SELECT grant_id FROM delegations WHERE client=?)",[&client])?;
                }
            }
            db.execute("DELETE FROM oauth_clients", [])?;
            for (client, registration) in active {
                db.execute(
                    "INSERT INTO oauth_clients VALUES(?,?,?)",
                    params![client, issuer, registration],
                )?;
            }
            Ok(Value::Null)
        }
        OAuth::Begin {
            client,
            state,
            challenge,
        } => {
            db.execute("DELETE FROM oauth_flow WHERE deadline<=unixepoch()", [])?;
            ensure!(
                db.query_row("SELECT count(*)<256 FROM oauth_flow", [], |r| r
                    .get::<_, bool>(0))?,
                Forbidden
            );
            let request = random_hex::<16>()?;
            let cookie = random_hex::<32>()?;
            db.execute("INSERT INTO oauth_flow(request,client,state,challenge,cookie,deadline) VALUES(?,?,?,?,?,unixepoch()+300)",
                params![request,client.client_id,state,challenge,digest(&cookie)?])?;
            Ok(json!({"request":request,"cookie":cookie}))
        }
        OAuth::Poll { request, cookie } => {
            let (state,client,approved):(String,String,bool)=db.query_row("SELECT state,client,grant_id IS NOT NULL FROM oauth_flow WHERE request=? AND cookie=? AND deadline>unixepoch()",params![request,digest(&cookie)?],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            if !approved {
                return Ok(Value::Null);
            }
            let code = random_hex::<32>()?;
            db.execute(
                "UPDATE oauth_flow SET cookie=NULL,code=?,deadline=unixepoch()+60 WHERE request=?",
                params![digest(&code)?, request],
            )?;
            Ok(
                json!({"code":code,"state":state,"redirect_uri":registration(db,&client)?.redirect_uri}),
            )
        }
        OAuth::Exchange {
            client,
            redirect,
            challenge,
            code,
        } => {
            ensure!(
                registration(db, &client)?.redirect_uri == redirect,
                Forbidden
            );
            let id:String=db.query_row("DELETE FROM oauth_flow WHERE client=? AND code=? AND challenge=? AND deadline>unixepoch() RETURNING grant_id",params![client,digest(&code)?,challenge],|r|r.get(0))?;
            exchange(db, &id)
        }
        OAuth::Refresh { client, token } => {
            let hash = digest(&token)?;
            let (id,spent,created):(String,bool,i64)=db.query_row("SELECT r.grant_id,r.spent,r.created FROM oauth_refresh r JOIN delegations d USING(grant_id) WHERE r.digest=? AND d.client=?",params![hash,client],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            let idle = delegation::policy(db)?.idle_days * 86400;
            if spent || created.saturating_add(idle) <= now(db)? {
                // Commit revocation even though the protocol returns invalid_grant.
                if credential(db, &id)?.revoked_at.is_none() {
                    revoke(db, &id)?;
                    super::super::audit::append(
                        db,
                        None,
                        None,
                        "oauth_refresh",
                        Some(&id),
                        if spent { "replayed" } else { "denied" },
                    )?;
                }
                return Ok(Value::Null);
            }
            db.execute("UPDATE oauth_refresh SET spent=1 WHERE digest=?", [hash])?;
            exchange(db, &id)
        }
        OAuth::Revoke { client, token } => {
            let id=db.query_row("SELECT d.grant_id FROM delegations d WHERE d.client=?1 AND d.grant_id IN
               (SELECT grant_id FROM oauth_refresh WHERE digest=?2 UNION SELECT parent_id FROM auth_credentials WHERE digest=?2)",params![client,digest(&token)?],|r|r.get::<_,String>(0)).optional()?;
            if let Some(id) = id {
                if credential(db, &id)?.revoked_at.is_none() {
                    revoke(db, &id)?;
                    super::super::audit::append(db, None, None, "oauth_revoke", Some(&id), "ok")?;
                }
            }
            Ok(Value::Null)
        }
    }
}
