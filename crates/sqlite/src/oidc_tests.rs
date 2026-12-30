const ISSUER: &str = "https://issuer.example.test";
fn claim(time: i64, role: Option<Role>) -> OidcLogin {
    OidcLogin {
        issuer: ISSUER.into(),
        subject: "provider-subject-not-public".into(),
        name: "Alex".into(),
        role,
        provision: true,
        issued_at: time,
        expires_at: time + 600,
    }
}
fn clock(store: &SqliteStore) -> i64 {
    now(&store.connection().unwrap()).unwrap() - 100
}

#[test]
fn oidc_exact_binding_provision_gate_and_credential_redaction() -> Result<()> {
    let (db, admin) = setup()?;
    let t = clock(&db);
    let claims = |time| claim(time, Some(Role::Member));
    db.configure_oidc(None, false)?;
    assert!(db.oidc_login(claims(t), None).is_err());
    db.configure_oidc(Some(ISSUER), false)?;
    assert!(db
        .oidc_login(
            OidcLogin {
                provision: false,
                ..claims(t)
            },
            None
        )
        .is_err());
    assert_eq!(db.export()?.identities.len(), 2);
    let first = db.oidc_login(claims(t), Some(1))?;
    let user = db.authenticate(secret(&first))?.actor.id;
    assert_ne!(user, admin.actor.id);
    let duplicate = db.oidc_login(
        OidcLogin {
            subject: "Another".into(),
            ..claims(t)
        },
        None,
    )?;
    assert_ne!(duplicate["principal_id"], user);
    let renamed = db.oidc_login(
        OidcLogin {
            name: "New name".into(),
            provision: false,
            ..claims(t + 1)
        },
        None,
    )?;
    assert_eq!(renamed["principal_id"], user);
    assert_eq!(identities::get(&*db.connection()?, &user)?.name, "New name");
    let other = "https://second.example.test";
    db.configure_oidc(Some(other), false)?;
    assert!(db.oidc_login(claims(t + 2), None).is_err());
    assert!(db.authenticate(secret(&renamed)).is_err());
    let unrelated = db.oidc_login(
        OidcLogin {
            issuer: other.into(),
            ..claims(t + 2)
        },
        None,
    )?;
    assert_ne!(unrelated["principal_id"], user);
    db.configure_oidc(Some(ISSUER), false)?;
    let same = db.oidc_login(claims(t + 3), None)?;
    assert_eq!(same["principal_id"], user);
    let archive = db.export()?;
    let audit = db.manage(
        BOOTSTRAP,
        Manage::SearchAudit {
            filter: Default::default(),
        },
    )?;
    for data in [
        json!(archive),
        audit,
        db.manage(BOOTSTRAP, Manage::ListCredentials)?,
    ] {
        let raw = data.to_string();
        assert!(!raw.contains(ISSUER) && !raw.contains("provider-subject-not-public"));
        assert!(!raw.contains(secret(&first)) && !raw.contains(secret(&same)));
    }
    let restored = SqliteStore::open(Path::new(":memory:"))?;
    restored.restore(archive)?;
    assert!(!restored.enrolled()?);
    assert!(!oidc::bound(&*restored.connection()?, &user)?);
    Ok(())
}

#[test]
fn oidc_demotion_and_denial_revoke_access_even_after_later_logins() -> Result<()> {
    let (db, _) = setup()?;
    let t = clock(&db);
    db.configure_oidc(Some(ISSUER), false)?;
    let admin = db.oidc_login(claim(t, Some(Role::Admin)), None)?;
    let user = admin["principal_id"].as_str().unwrap();
    let bot = add(&db, "Bot", Some(user))?;
    let worker = token(&db, &bot, None, true)?;
    let child = db.manage(secret(&worker), Manage::StartSession)?;
    let before = db.authenticate(secret(&worker))?;
    assert_eq!(before.expires_at, Some(t + 600));
    let issued = child["issued_at"].as_i64().unwrap();
    let child_expiry = child["expires_at"].as_i64().unwrap();
    assert!((issued + 299..=issued + 300).contains(&child_expiry));
    assert!(child_expiry < t + 600);
    // Increasing the child lifetime still cannot outlive the owner's lease.
    let mut policy = delegation::policy(&*db.connection()?)?;
    policy.access_seconds = 900;
    db.manage(BOOTSTRAP, Manage::SetAccessPolicy { policy })?;
    assert_eq!(
        db.manage(secret(&worker), Manage::StartSession)?["expires_at"],
        t + 600
    );
    assert!(!before.admin() && before.can_write());
    set(&db, user, Role::Admin, projects(&["APP"]))?;
    assert!(db.revalidate(&before).is_err());
    let restricted = db.oidc_login(claim(t + 1, Some(Role::Admin)), None)?;
    let permissions = db.authenticate(secret(&restricted))?;
    assert!(!permissions.admin() && !permissions.create_projects);
    assert_eq!(permissions.projects, projects(&["APP"]));
    let viewer = db.oidc_login(claim(t + 3, Some(Role::Viewer)), None)?;
    assert!(db.authenticate(secret(&admin)).is_err());
    assert!(db.authenticate(secret(&restricted)).is_err());
    assert!(set(&db, user, Role::Admin, None).is_err());
    assert!(db
        .oidc_login(claim(t + 2, Some(Role::Admin)), None)
        .is_err());
    for key in [&viewer, &worker, &child] {
        let current = db.authenticate(secret(key))?;
        assert_eq!(current.projects, projects(&["APP"]));
        assert!(!current.can_write());
    }
    let denied = 42;
    assert!(db.oidc_login(claim(t + 4, None), Some(denied)).is_err());
    assert!(db
        .oidc_login(claim(t + 4, Some(Role::Admin)), None)
        .is_err());
    assert!(db
        .oidc_login(claim(t + 3, Some(Role::Admin)), None)
        .is_err());
    let audit = db.manage(
        BOOTSTRAP,
        Manage::SearchAudit {
            filter: Default::default(),
        },
    )?;
    assert!(audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["request_id"] == format!("{denied:032x}")
            && e["action"] == "oidc_login"
            && e["outcome"] == "denied"
            && e["resource"] == user));
    let replacement = db.oidc_login(claim(t + 5, Some(Role::Member)), None)?;
    assert_eq!(replacement["principal_id"], user);
    for key in [&viewer, &worker, &child] {
        assert!(db.authenticate(secret(key)).is_err());
    }
    assert!(db
        .oidc_login(claim(t + 5, Some(Role::Admin)), None)
        .is_err());
    assert!(db.authenticate(secret(&replacement)).is_err());
    Ok(())
}

#[test]
fn oidc_restart_owner_lease_and_disabling_cover_agent_tokens_and_sessions() -> Result<()> {
    let (db, _) = setup()?;
    db.configure_oidc(Some(ISSUER), false)?;
    let t = clock(&db);
    let callback = |time| db.oidc_login(claim(time, Some(Role::Member)), None);
    let first = callback(t)?;
    let user = first["principal_id"].as_str().unwrap();
    let agent = add(&db, "Helper", Some(user))?;
    let worker = token(&db, &agent, None, true)?;
    let prior = db.authenticate(secret(&worker))?;
    let child = db.manage(secret(&worker), Manage::StartSession)?;
    db.configure_oidc(Some(ISSUER), false)?;
    assert!(db.authenticate(secret(&worker)).is_err());
    assert!(db.revalidate(&prior).is_err());
    assert!(callback(t).is_err());
    let next = callback(t + 1)?;
    assert!(db.authenticate(secret(&first)).is_err());
    assert!(db.authenticate(secret(&child)).is_err());
    let access = db.authenticate(secret(&worker))?;
    assert_eq!(access.expires_at, Some(t + 601));
    db.connection()?
        .execute("UPDATE oidc_bindings SET lease_until=unixepoch()-1", [])?;
    assert!(db.authenticate(secret(&worker)).is_err());
    assert!(db.authenticate(secret(&next)).is_err());
    assert!(db.revalidate(&access).is_err());
    let fresh = callback(t + 2)?;
    assert!(db.authenticate(secret(&worker))?.can_write());
    disable(&db, user)?;
    assert!(db.authenticate(secret(&worker)).is_err());
    assert!(db.authenticate(secret(&fresh)).is_err());
    assert!(callback(t + 3).is_err());
    db.connection()?
        .execute("UPDATE identities SET active=1 WHERE id=?", [user])?;
    assert!(token(&db, &agent, None, true).is_err());
    callback(t + 4)?;
    assert!(db.authenticate(secret(&worker)).is_err());
    let new_worker = token(&db, &agent, None, true)?;
    db.configure_oidc(None, false)?;
    assert!(db.authenticate(secret(&new_worker)).is_err());
    Ok(())
}

#[test]
fn oidc_enforcement_fails_closed_and_preserves_offline_recovery() -> Result<()> {
    use docketed_storage::TransactionalWriter;
    let (db, bootstrap) = setup()?;
    let local_child = db.manage(BOOTSTRAP, Manage::StartSession)?;
    let local_bot = add(&db, "Local", Some(&bootstrap.actor.id))?;
    let local_token = token(&db, &local_bot, None, true)?;
    let t = clock(&db);
    db.configure_oidc(Some(ISSUER), true)?;
    for key in [BOOTSTRAP, secret(&local_child), secret(&local_token)] {
        assert!(db.authenticate(key).is_err());
    }
    assert!(db.revalidate(&bootstrap).is_err());
    let login = db.oidc_login(claim(t, Some(Role::Admin)), None)?;
    let key = secret(&login);
    assert_eq!(login["kind"], "oidc");
    let access = db.authenticate(key)?;
    assert!(access.admin());
    let recovery = bootstrap.credential_id.as_ref().unwrap().clone();
    let issue = |id: &str| Manage::Issue {
        principal_id: id.into(),
        name: "Example".into(),
        projects: None,
        write: true,
        expires_at: t + 7200,
    };
    for attempt in [
        Manage::StartSession,
        Manage::RenewSession,
        Manage::Rotate { id: id(&login) },
        Manage::Rotate {
            id: recovery.clone(),
        },
        Manage::Revoke { id: recovery },
        Manage::SetGrant {
            user_id: bootstrap.actor.id.clone(),
            role: Role::Viewer,
            projects: None,
            create_projects: false,
        },
        issue(&access.actor.id),
        issue(&bootstrap.actor.id),
        issue(&local_bot),
    ] {
        assert!(db.manage(key, attempt).is_err());
    }
    let save = docketed_core::model::Operation::SaveIdentity(SaveIdentity {
        id: Some(bootstrap.actor.id.clone()),
        expected_revision: Some(1),
        name: "Renamed".into(),
        owner_id: None,
        instance: None,
        active: true,
    });
    assert!(db.write(save, &access).is_err());
    let other = db.oidc_login(
        OidcLogin {
            subject: "Member".into(),
            ..claim(t, Some(Role::Member))
        },
        None,
    )?;
    let member = other["principal_id"].as_str().unwrap();
    assert!(db
        .manage(
            key,
            Manage::SetGrant {
                user_id: member.into(),
                role: Role::Admin,
                projects: None,
                create_projects: true
            }
        )
        .is_err());
    db.manage(
        key,
        Manage::SetGrant {
            user_id: member.into(),
            role: Role::Member,
            projects: projects(&["APP"]),
            create_projects: false,
        },
    )?;
    let agent = add(&db, "Codex", Some(member))?;
    let worker = db.manage(key, issue(&agent))?;
    assert_eq!(
        db.authenticate(secret(&worker))?.projects,
        projects(&["APP"])
    );
    db.manage(key, Manage::SignOut)?;
    assert!(db.authenticate(key).is_err());
    assert!(db.authenticate(BOOTSTRAP).is_err());
    db.configure_oidc(Some(ISSUER), false)?;
    assert!(db.authenticate(BOOTSTRAP)?.admin());
    assert!(db.authenticate(secret(&local_child)).is_err());
    assert!(db.authenticate(secret(&local_token)).is_ok());
    Ok(())
}

#[test]
fn oidc_no_expiring_recovery_admin_or_stale_initial_provisioning() -> Result<()> {
    let (db, admin) = setup()?;
    let t = clock(&db);
    db.configure_oidc(Some(ISSUER), false)?;
    assert!(db.oidc_login(claim(t, None), None).is_err());
    assert!(db.oidc_login(claim(t, Some(Role::Admin)), None).is_err());
    assert!(db
        .oidc_login(claim(t - 1, Some(Role::Admin)), None)
        .is_err());
    assert_eq!(db.export()?.identities.len(), 2);
    let admin_session = db.oidc_login(claim(t + 1, Some(Role::Admin)), None)?;
    assert!(disable(&db, &admin.actor.id).is_err());
    db.connection()?.execute(
        "UPDATE auth_credentials SET expires_at=unixepoch()+7200 WHERE principal_id=?",
        [&admin.actor.id],
    )?;
    assert!(db.configure_oidc(Some(ISSUER), true).is_err());
    assert!(db.authenticate(BOOTSTRAP)?.admin());
    assert!(db.authenticate(secret(&admin_session))?.admin());
    Ok(())
}

#[test]
fn managed_membership_and_renewable_devices_preserve_cutoffs() -> Result<()> {
    use docketed_storage::auth::SyncAction;
    let (db, _) = setup()?;
    let configure = |profile: &str| {
        db.oidc_sync(SyncAction::Configure {
            issuer: ISSUER.into(),
            enforced: true,
            profile: profile.into(),
            freshness: 300,
        })
    };
    configure("unchanged")?;
    let t = clock(&db);
    let claims = claim(t, Some(Role::Member));
    let subject = claims.subject.clone();
    let device = db.oidc_login(claims, None)?;
    let session = secret(&device);
    let original = db.authenticate(session)?;
    assert_eq!(original.projects, Some(Vec::new()));
    db.oidc_sync(SyncAction::Attach {
        credential: id(&device),
        sealed: vec![7; 50],
    })?;
    configure("unchanged")?;
    assert!(db.authenticate(session)?.approval.unwrap().renewable);
    assert_eq!(db.oidc_jobs(false)?.len(), 1);
    let sync = |role| {
        db.oidc_sync(SyncAction::Reconcile {
            subject: subject.clone(),
            checked: clock(&db) + 100,
            role,
        })
    };
    sync(Some(Role::Member))?;
    db.revalidate(&original)?;
    db.connection()?
        .execute("UPDATE oidc_bindings SET directory_until=unixepoch()-1", [])?;
    configure("unchanged")?;
    assert!(db.authenticate(session).is_err());
    sync(Some(Role::Member))?;
    assert!(db.authenticate(session).is_ok());
    db.manage(session, Manage::SignOutEverywhere)?;
    assert!(db.authenticate(session).is_err());
    assert!(db
        .oidc_sync(SyncAction::Renew {
            credential: id(&device),
            sealed: vec![8; 50],
            claims: claim(t + 110, Some(Role::Member))
        })
        .is_err());
    let second = db.oidc_login(claim(t + 110, Some(Role::Member)), None)?;
    db.oidc_sync(SyncAction::Attach {
        credential: id(&second),
        sealed: vec![7; 50],
    })?;
    configure("new policy")?;
    assert!(db.authenticate(secret(&second)).is_err());
    assert_eq!(
        db.connection()?
            .query_row("SELECT count(*) FROM oidc_devices", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    Ok(())
}
