//! A real authenticated multi-server integration run by tests/workspaces/run.sh.
//! The ordinary unit suite has no server binaries or enrollment files.
use docketed_client::{Client, Error, TicketRef, Workspaces};
use docketed_core::model::Operation;
use docketed_sqlite::SqliteStore;
use docketed_storage::Service;
use serde_json::{json, Value};
use std::{
    fs,
    future::Future,
    path::Path,
    pin::Pin,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};

const SERVER: &str = "/build/target/debug/docketed-server";
const WAIT: Duration = Duration::from_secs(12);

struct Instance {
    directory: tempfile::TempDir,
    address: &'static str,
    process: Option<Child>,
}

impl Instance {
    async fn new(address: &'static str) -> Self {
        let mut instance = Self {
            directory: tempfile::tempdir().unwrap(),
            address,
            process: None,
        };
        let status = instance
            .command()
            .args([
                "enroll",
                "--database",
                "tickets.sqlite3",
                "--auth-token-file",
                "admin",
                "--admin-name",
                "Test owner",
            ])
            .status()
            .unwrap();
        assert!(status.success(), "enrollment failed");
        instance.start().await;
        instance
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(SERVER);
        cmd.current_dir(self.directory.path())
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    async fn start(&mut self) {
        assert!(self.process.is_none());
        let child = self
            .command()
            .args([
                "--database",
                "tickets.sqlite3",
                "--auth",
                "required",
                "--bind",
                self.address,
            ])
            .spawn()
            .unwrap();
        self.process = Some(child);
        timeout(WAIT, async {
            loop {
                let child = self.process.as_mut().unwrap();
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "server exited on startup"
                );
                if tokio::net::TcpStream::connect(self.address).await.is_ok() {
                    return;
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .expect("server failed to bind");
    }

    fn crash(&mut self) {
        if let Some(mut child) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    async fn admin(&self) -> Client {
        let token = fs::read_to_string(self.directory.path().join("admin")).unwrap();
        Client::connect(&self.url(), Some(token.trim()))
            .await
            .unwrap()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.crash();
    }
}

fn operation(name: &str, input: Value) -> Operation {
    serde_json::from_value(json!({"op":name,"input":input})).unwrap()
}

fn create(title: &str) -> Operation {
    operation(
        "create_ticket",
        json!({"project":"APP","title":title,"request_id":"initial"}),
    )
}

fn detail(workspace: &str) -> TicketRef {
    TicketRef {
        workspace: workspace.to_owned(),
        id: "APP-1".into(),
    }
}

fn update(title: &str) -> Operation {
    operation(
        "update_ticket",
        json!({"id":"APP-1","title":title,"expected_revision":1}),
    )
}

// Poll the actual watch loop only when consuming notifications. This lets
// the test deliberately miss writes between disconnect and reconnect without
// races against the reconnect timer or changing the production backoff.
struct Observer {
    watch: Pin<Box<dyn Future<Output = ()>>>,
    events: mpsc::UnboundedReceiver<Value>,
}

impl Observer {
    fn new(client: Client, actor: String) -> Self {
        let (send, events) = mpsc::unbounded_channel();
        let watch = Box::pin(async move {
            client
                .watch(&actor, |v| {
                    send.send(v).unwrap();
                })
                .await;
        });
        Self { watch, events }
    }

    async fn next(&mut self, kind: &str) -> Value {
        let event = timeout(WAIT, async {
            tokio::select! {
                biased;
                event = self.events.recv() => event.expect("event stream closed"),
                () = &mut self.watch => self.events.try_recv().expect("watch terminated"),
            }
        })
        .await
        .expect("workspace event timeout");
        assert_eq!(event["kind"], kind);
        event
    }
}

async fn editor(server: &Instance, owner: &Client) -> (Client, String) {
    let id = owner
        .run(operation(
            "save_identity",
            json!({"name":"Editor","active":true}),
        ))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    owner.manage(json!({"action":"set_grant","user_id":id,"role":"member","projects":["APP"],"create_projects":false})).await.unwrap();
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let issued = owner
        .manage(
            json!({"action":"issue","principal_id":id,"name":"Editor token",
        "projects":["APP"],"write":true,"expires_at":expires}),
        )
        .await
        .unwrap();
    let client = Client::connect(&server.url(), issued["secret"].as_str())
        .await
        .unwrap();
    assert_eq!(client.whoami().await.unwrap()["actor"]["id"], id);
    (client, id)
}

#[tokio::test]
#[ignore = "Run tests/workspaces/run.sh inside a disposable, networkless Docker container"]
async fn two_real_servers_recover_missed_assignments_without_replaying_writes() {
    let marker = std::env::var("WORKSPACES_DOCKER_RUN_ID").expect("Use tests/workspaces/run.sh");
    let suffix = marker.strip_prefix("docketed-workspaces-").unwrap();
    assert!(suffix.len() == 24 && suffix.bytes().all(|b| b.is_ascii_hexdigit()));

    let mut first = Instance::new("127.0.0.1:47911").await;
    let second = Instance::new("127.0.0.1:47912").await;
    assert!(matches!(
        Client::connect(&first.url(), None).await,
        Err(Error::Http(401))
    ));
    let owner = first.admin().await;
    let actor = owner.whoami().await.unwrap()["actor"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut workspaces = Workspaces::default();
    let embedded = Service::new(
        Box::new(SqliteStore::open(Path::new(":memory:")).unwrap()),
        |_| {},
    );
    workspaces
        .insert("local", Client::embedded(Arc::new(embedded)))
        .unwrap();
    workspaces.insert("first", owner.clone()).unwrap();
    workspaces.insert("second", second.admin().await).unwrap();
    for name in ["first", "second", "local"] {
        workspaces
            .run(
                name,
                operation("add_project", json!({"prefix":"APP","name":name})),
            )
            .await
            .unwrap();
        let receipt = workspaces.run(name, create(name)).await.unwrap();
        assert_eq!(receipt["id"], "APP-1");
    }
    let (writer, editor_id) = editor(&first, &owner).await;
    let mut rejected = Vec::new();
    timeout(WAIT, owner.watch(&editor_id, |v| rejected.push(v)))
        .await
        .expect("identity mismatch was retried");
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0]["kind"], "offline");

    let mut observer = Observer::new(owner.clone(), actor.clone());
    let connected = observer.next("connected").await;
    assert_eq!(connected["access"]["actor"]["id"], actor);
    assert_eq!(observer.next("resync").await["reviews"], 0);
    writer.run(update("Concurrent edit")).await.unwrap();
    let change = observer.next("change").await;
    assert_eq!(change["tickets"], json!([{"id":"APP-1","revision":2}]));
    assert!(matches!(
        owner.run(update("Stale edit")).await,
        Err(Error::Conflict(2))
    ));

    first.crash();
    observer.next("offline").await;
    let offline = operation(
        "create_ticket",
        json!({"project":"APP","title":"Offline attempt","request_id":"offline"}),
    );
    assert!(matches!(
        workspaces.run("first", offline).await,
        Err(Error::Transport)
    ));
    workspaces
        .run("second", update("Still online"))
        .await
        .unwrap();
    assert_eq!(
        workspaces.ticket(&detail("local"), None).await.unwrap()["ticket"]["title"],
        "local"
    );
    // Observe an actual failed reconnect attempt while the server is down.
    observer.next("offline").await;

    first.start().await;
    writer
        .run(operation(
            "assign_ticket",
            json!({"id":"APP-1","assignee_id":editor_id,"expected_revision":2}),
        ))
        .await
        .unwrap();
    writer
        .run(operation(
            "update_ticket",
            json!({"id":"APP-1","status":"In review","expected_revision":3}),
        ))
        .await
        .unwrap();
    assert_eq!(
        observer.next("connected").await["access"]["actor"]["id"],
        actor
    );
    assert_eq!(observer.next("resync").await["reviews"], 1);
    let restored = workspaces.ticket(&detail("first"), None).await.unwrap();
    assert_eq!(restored["ticket"]["title"], "Concurrent edit");
    assert_eq!(restored["ticket"]["revision"], 4);
    assert_eq!(restored["ticket"]["assignee_id"], editor_id);
    // An explicit idempotent retry after restart still returns its original
    // receipt. The rejected offline write must never run in any workspace.
    let retry = owner.run(create("first")).await.unwrap();
    assert_eq!(retry["id"], "APP-1");
    assert_eq!(retry["revision"], 1);
    for (name, title) in [
        ("first", "Concurrent edit"),
        ("second", "Still online"),
        ("local", "local"),
    ] {
        let hits = workspaces
            .run(name, operation("search_tickets", json!({"project":"APP"})))
            .await
            .unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["title"], title);
    }
    writer
        .run(operation(
            "unassign_ticket",
            json!({"id":"APP-1","expected_revision":4}),
        ))
        .await
        .unwrap();
    assert_eq!(observer.next("change").await["tickets"][0]["revision"], 5);
}
