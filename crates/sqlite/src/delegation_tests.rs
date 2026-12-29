#[test]
fn owner_delegation_has_a_nonexpanding_ceiling_and_auditable_cutoff() -> Result<()> {
    let (s, _) = setup()?;
    let alice = add(&s, "Alice", None)?;
    let bob = add(&s, "Bob", None)?;
    for user in [&alice, &bob] {
        set(&s, user, Role::Member, None)?;
    }
    let a = token(&s, &alice, projects(&["APP"]), true)?;
    let b = token(&s, &bob, None, true)?;
    let register = || Manage::RegisterAgent {
        name: "Codex".into(),
        instance: "Mac".into(),
    };
    assert!(s.manage(secret(&a), register()).is_err());
    let mut policy = delegation::policy(&*s.connection()?)?;
    policy.self_service = true;
    assert!(s
        .manage(
            secret(&a),
            Manage::SetAccessPolicy {
                policy: policy.clone()
            }
        )
        .is_err());
    s.manage(BOOTSTRAP, Manage::SetAccessPolicy { policy })?;
    let agent = s.manage(secret(&a), register())?;
    let other = s.manage(secret(&b), register())?;
    let until = a["expires_at"].as_i64().unwrap();
    let issue = |target: &Value, project: &str, expires_at: i64| Manage::IssueAgent {
        principal_id: id(target),
        name: "Device".into(),
        write: true,
        projects: vec![project.into()],
        expires_at,
    };
    for denied in [
        issue(&agent, "DOC", until),
        issue(&other, "APP", until),
        issue(&agent, "APP", until + 1),
    ] {
        assert!(s.manage(secret(&a), denied).is_err());
    }
    let key = s.manage(secret(&a), issue(&agent, "APP", until))?;
    assert!(s.manage(secret(&key), register()).is_err());
    assert!(s.manage(secret(&key), Manage::MyAgents).is_err());
    assert!(!s
        .manage(secret(&b), Manage::MyAgents)?
        .to_string()
        .contains(&id(&key)));
    assert!(s
        .manage(secret(&b), Manage::RotateAgent { id: id(&key) })
        .is_err());
    assert!(s
        .manage(secret(&b), Manage::RevokeAgent { id: id(&key) })
        .is_err());
    let rotated = s.manage(secret(&a), Manage::RotateAgent { id: id(&key) })?;
    assert!(s.authenticate(secret(&key)).is_err());
    let session = s.manage(secret(&rotated), Manage::StartSession)?;
    set(&s, &alice, Role::Viewer, projects(&["DOC"]))?;
    set(&s, &alice, Role::Member, None)?;
    for k in [&rotated, &session] {
        let who = s.authenticate(secret(k))?;
        assert!(!who.can_read("APP") && !who.write);
    }
    s.manage(BOOTSTRAP, Manage::Revoke { id: id(&a) })?;
    assert!(s.authenticate(secret(&rotated)).is_err());
    assert!(s.authenticate(secret(&session)).is_err());
    let db = s.connection()?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM audit_events WHERE action='rotate_agent' AND outcome='ok'",
            [],
            |r| r.get::<_, i32>(0)
        )?,
        1
    );
    Ok(())
}
