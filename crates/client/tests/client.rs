use axum::{
    body::{Body, Bytes},
    extract::Request,
    http::{
        header::{AUTHORIZATION, CONTENT_TYPE},
        StatusCode,
    },
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use docketed_client::{validate_endpoint, Client, Error, ProjectRef, TicketRef, Workspaces};
use docketed_core::{
    model::{Operation, Relation},
    Caller, Conflict,
};
use docketed_sqlite::SqliteStore;
use docketed_storage::{auth::Access, fault, Service};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};

// No process credentials are read by the fixtures.
fn credential() -> String {
    "a".repeat(64)
}

fn store() -> Arc<Service> {
    Arc::new(Service::new(
        Box::new(SqliteStore::open(Path::new(":memory:")).unwrap()),
        |_| {},
    ))
}

struct Server {
    base: String,
    task: JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn serve(router: Router) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Server { base, task }
}

fn api(version: u64, authenticated: bool) -> Router {
    Router::new()
        .route("/api/v1/capabilities", get(move || async move {
            Json(json!({"api_version":version,"version":"1.0.5","capabilities":["operations","whoami","auth","events"]}))
        }))
        .route("/api/v1/whoami",get(move || async move {
            let mut access=Access::local(Caller::Human.into());
            if authenticated {
                access.credential_id=Some("test-id".into());
                access.approval=Some(docketed_storage::auth::ApprovalInfo{
                    id:"test-id".into(),expires_at:2000000000,renewable:true
                });
            }
            Json(access)
        }))
}

fn operation(name: &str, input: Value) -> Operation {
    serde_json::from_value(json!({"op":name,"input":input})).unwrap()
}

async fn service_server(token: &str) -> Server {
    let store = store();
    let expected = Arc::new(format!("Bearer {token}"));
    let app = api(1, true)
        .route(
            "/api/v1/operations",
            post(move |Json(op): Json<Operation>| async move {
                match store.run(op, Caller::Human) {
                    Ok(v) => {
                        Json(if v.is_array() { json!({"items":v}) } else { v }).into_response()
                    }
                    Err(err) => {
                        let code = if err.is::<Conflict>() {
                            StatusCode::CONFLICT
                        } else {
                            StatusCode::BAD_REQUEST
                        };
                        (code, Json(fault(&err))).into_response()
                    }
                }
            }),
        )
        .route(
            "/api/v1/auth",
            post(|Json(input): Json<Value>| async move {
                assert_eq!(input["action"], "list_grants");
                Json(json!({"items":[]}))
            }),
        )
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let expected = expected.clone();
            async move {
                if request
                    .headers()
                    .get(AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    != Some(expected.as_str())
                {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                next.run(request).await
            }
        }));
    serve(app).await
}

#[test]
fn endpoint_policy_precedes_credential_use() {
    for (input, expected) in [
        ("https://EXAMPLE.org:443/", "https://example.org"),
        ("https://example.org:8443", "https://example.org:8443"),
        ("http://127.0.0.1:47831/", "http://127.0.0.1:47831"),
        ("http://[::1]:47831", "http://[::1]:47831"),
    ] {
        assert_eq!(validate_endpoint(input).unwrap(), expected);
    }
    for url in [
        "file:///db",
        "https://",
        "http://server",
        "http://localhost:47831",
        "http://127.1",
        "http://2130706433",
        "http://0x7f000001",
        "http://[::ffff:127.0.0.1]",
        "https://name:password@example.org",
        "https://@example.org",
        "https://example.org?q=secret",
        "https://example.org#token",
        "https://example.org/mcp",
        "https://example.org/../",
        "https://example.org:0",
        "https://example.org:",
        "https://example.org\n",
        "https://example.org\\@127.0.0.1",
    ] {
        assert!(validate_endpoint(url).is_err(), "{url}");
    }
}

#[tokio::test]
async fn duplicate_ticket_ids_across_three_independent_workspaces() {
    let a = credential();
    let b = "b".repeat(64);
    let first = service_server(&a).await;
    let second = service_server(&b).await;
    let mut clients = Workspaces::default();
    clients.insert("local", Client::embedded(store())).unwrap();
    clients
        .insert("one", Client::connect(&first.base, Some(&a)).await.unwrap())
        .unwrap();
    clients
        .insert(
            "two",
            Client::connect(&second.base, Some(&b)).await.unwrap(),
        )
        .unwrap();
    assert!(matches!(
        Client::connect(&first.base, Some(&b)).await,
        Err(Error::Http(401))
    ));
    let one = clients.get("one").unwrap();
    assert!(matches!(
        clients.insert("local", one.clone()),
        Err(Error::DuplicateWorkspace)
    ));
    assert_eq!(one.whoami().await.unwrap()["credential_id"], "test-id");
    assert_eq!(
        one.whoami().await.unwrap()["approval"]["expires_at"],
        2000000000
    );
    assert_eq!(one.capabilities().await.unwrap()["api_version"], 1);
    assert_eq!(
        one.manage(json!({"action":"list_grants"})).await.unwrap(),
        json!({"items":[]})
    );
    for id in ["local", "one", "two"] {
        assert_eq!(
            clients.run(id, Operation::ListProjects).await.unwrap(),
            json!([])
        );
        clients
            .run(
                id,
                operation("add_project", json!({"prefix":"APP","name":id})),
            )
            .await
            .unwrap();
        let created = clients
            .run(
                id,
                operation("create_ticket", json!({"project":"APP","title":id})),
            )
            .await
            .unwrap();
        assert_eq!(created["id"], "APP-1");
        assert!(clients
            .run(id, operation("aggregate_tickets", json!({"search":{}})))
            .await
            .unwrap()
            .is_array());
        for op in [
            Operation::ListUsers,
            Operation::ListLabels,
            Operation::ListTargetVersions,
            Operation::ListSavedViews,
        ] {
            assert!(clients.run(id, op).await.unwrap().is_array());
        }
    }
    assert!(matches!(
        one.run(Operation::ListDashboards).await,
        Err(Error::Unsupported("dashboards"))
    ));
    for op in [
        operation(
            "create_ticket",
            json!({"project":"APP","title":"PR","pull_request_url":"https://github.com/team/app/pull/2"}),
        ),
        operation(
            "update_ticket",
            json!({"id":"APP-1","expected_revision":1,"target_branch":"main"}),
        ),
    ] {
        assert!(matches!(
            one.run(op).await,
            Err(Error::Unsupported("pull requests"))
        ));
    }
    let reference = |name: &str| TicketRef {
        workspace: name.into(),
        id: "APP-1".into(),
    };
    for id in ["local", "one", "two"] {
        let detail = clients.ticket(&reference(id), None).await.unwrap();
        assert_eq!(detail["ticket"]["title"], id);
        let project = ProjectRef {
            workspace: id.into(),
            prefix: "APP".into(),
        };
        let hits = clients
            .search(&project, serde_json::from_value(json!({})).unwrap())
            .await
            .unwrap();
        assert_eq!(hits[0]["title"], id);
        assert!(matches!(
            clients
                .search(
                    &project,
                    serde_json::from_value(json!({"project":"OTHER"})).unwrap()
                )
                .await,
            Err(Error::WorkspaceMismatch)
        ));
        let stale = operation(
            "update_ticket",
            json!({"id":"APP-1","title":"stale","expected_revision":2}),
        );
        let error = clients.run(id, stale).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "Revision conflict. Current revision is 1"
        );
    }
    assert!(matches!(
        clients
            .link(&reference("one"), Relation::Blocks, &reference("two"), 1)
            .await,
        Err(Error::WorkspaceMismatch)
    ));
    assert!(matches!(
        clients.ticket(&reference("missing"), None).await,
        Err(Error::UnknownWorkspace)
    ));
    first.task.abort();
    tokio::task::yield_now().await;
    let update = operation(
        "update_ticket",
        json!({"id":"APP-1","expected_revision":1,"title":"offline"}),
    );
    assert!(matches!(
        clients.run("one", update).await,
        Err(Error::Transport)
    ));
    for id in ["local", "two"] {
        assert_eq!(
            clients.ticket(&reference(id), None).await.unwrap()["ticket"]["title"],
            id
        );
    }
}

#[tokio::test]
async fn incompatible_servers_and_malformed_caller_are_rejected_at_connect() {
    let wrong = serve(api(2, false)).await;
    assert!(matches!(
        Client::connect(&wrong.base, None).await,
        Err(Error::Incompatible)
    ));
    let missing = serve(Router::new()).await;
    assert!(matches!(
        Client::connect(&missing.base, None).await,
        Err(Error::Incompatible)
    ));
    let anonymous = serve(api(1, false)).await;
    assert!(matches!(
        Client::connect(&anonymous.base, Some(&credential())).await,
        Err(Error::InvalidResponse)
    ));
    assert!(matches!(
        Client::connect(&anonymous.base, Some("bad")).await,
        Err(Error::InvalidCredential)
    ));
}

#[tokio::test]
async fn no_redirect_retry_or_secret_disclosure() {
    let sent = Arc::new(AtomicUsize::new(0));
    let calls = sent.clone();
    let app = api(1, true)
        .route(
            "/api/v1/operations",
            post(move || {
                let current = calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    match current {
                        0 => Redirect::temporary("/sink").into_response(),
                        1 => (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({"error":credential()})),
                        )
                            .into_response(),
                        _ => Json(json!({"items":[{"name":credential()}]})).into_response(),
                    }
                }
            }),
        )
        .route("/sink", post(|| async { StatusCode::UNAUTHORIZED }));
    let server = serve(app).await;
    let client = Client::connect(&server.base, Some(&credential()))
        .await
        .unwrap();
    assert!(!format!("{client:?}").contains(&credential()));
    for status in [307, 503] {
        let error = client.run(Operation::ListProjects).await.unwrap_err();
        assert!(matches!(error,Error::Http(code) if code==status));
        assert!(!format!("{error:?} {error}").contains(&credential()));
    }
    assert!(matches!(
        client.run(Operation::ListProjects).await,
        Err(Error::InvalidResponse)
    ));
    assert_eq!(sent.load(Ordering::SeqCst), 3);
}

fn chunks(parts: Vec<Bytes>, mime: &'static str) -> Response {
    let stream = tokio_stream::iter(parts.into_iter().map(Ok::<_, Infallible>));
    ([(CONTENT_TYPE, mime)], Body::from_stream(stream)).into_response()
}

#[tokio::test]
async fn response_and_request_bounds_apply_even_without_content_length() {
    let server = serve(api(1, false).route(
        "/api/v1/operations",
        post(|| async {
            chunks(
                vec![Bytes::from(vec![b' '; 1024 * 1024]); 9],
                "application/json",
            )
        }),
    ))
    .await;
    let client = Client::connect(&server.base, None).await.unwrap();
    let large = operation(
        "create_ticket",
        json!({"project":"APP","title":"T","description":"A".repeat(2*1024*1024)}),
    );
    assert!(matches!(client.run(large).await, Err(Error::TooLarge)));
    assert!(matches!(
        client.run(Operation::ListProjects).await,
        Err(Error::TooLarge)
    ));
}

#[tokio::test]
async fn request_deadline_limits_silent_server() {
    let started = Arc::new(tokio::sync::Notify::new());
    let request = started.clone();
    let server = serve(api(1, false).route(
        "/api/v1/operations",
        post(move || async move {
            request.notify_one();
            std::future::pending::<StatusCode>().await
        }),
    ))
    .await;
    let client = Client::connect(&server.base, None).await.unwrap();
    let response = tokio::spawn(async move { client.run(Operation::ListProjects).await });
    started.notified().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(21)).await;
    assert!(matches!(response.await.unwrap(), Err(Error::Timeout)));
}

#[tokio::test]
async fn event_stream_handles_chunk_boundaries_comments_and_disconnect() {
    let app=api(1,false).route("/api/v1/events",get(||async {
        chunks(vec![
            Bytes::from_static(b": keep-alive\r\n\r\nevent: res"),
            Bytes::from_static(b"ync\r\ndata: {\"reviews\":4}\r\n\r\nevent: change\ndata: {\"reviews\":5,\n"),
            Bytes::from_static(b"data: \"tickets\":[{\"id\":\"APP-1\",\"revision\":7}],\"project\":\"APP\"}\n\n")
        ],"text/event-stream; charset=utf-8")
    }));
    let server = serve(app).await;
    let mut events = Client::connect(&server.base, None)
        .await
        .unwrap()
        .subscribe()
        .await
        .unwrap();
    assert_eq!(
        events.next().await.unwrap(),
        json!({"kind":"resync","reviews":4})
    );
    assert_eq!(
        events.next().await.unwrap(),
        json!({"kind":"change","reviews":5,"tickets":[{"id":"APP-1","revision":7}],"project":"APP"})
    );
    assert!(matches!(events.next().await, Err(Error::Disconnected)));
}

#[tokio::test]
async fn event_payloads_are_bounded() {
    let app = api(1, false).route(
        "/api/v1/events",
        get(|| async { chunks(vec![Bytes::from(vec![b'x'; 65537])], "text/event-stream") }),
    );
    let server = serve(app).await;
    let mut events = Client::connect(&server.base, None)
        .await
        .unwrap()
        .subscribe()
        .await
        .unwrap();
    assert!(matches!(events.next().await, Err(Error::TooLarge)));
}
