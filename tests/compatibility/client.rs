// Compiled inside the disposable docketed-client integration-test target.
use axum::{
    routing::{get, post},
    Json, Router,
};
use docketed_client::{Client, Error};
use docketed_core::{model::Operation, Caller};
use docketed_storage::auth::Access;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

async fn server(capabilities: Value, calls: Arc<Mutex<Vec<Value>>>) -> String {
    let router=Router::new()
 .route("/api/v1/capabilities",get(move || async move{ Json(json!({
    "api_version":1, "version":"0.1.2", "capabilities":capabilities
 }))}))
 .route("/api/v1/whoami",get(|| async {Json(Access::local(Caller::Agent.into()))}))
 .route("/api/v1/operations",post(move |Json(op):Json<Value>| async move{
   calls.lock().unwrap().push(op.clone());
   match op["op"].as_str(){
   Some("list_projects")=>Json(json!({"items":[{"prefix":"LAB","name":"Previous server"}]})),
   Some("save_view")=>Json(json!({"id":"old","owner":"default","name":"Legacy","revision":1,"pinned":true,"search":{}})),
   _=>panic!("unexpected request to previous server")
   }
 }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

#[tokio::test]
async fn earlier_v1_keeps_supported_operations_and_rejects_new_features_locally() {
    // First v1 capabilities document from 3ce6af5, before dashboards and sharing.
    let calls = Arc::new(Mutex::new(Vec::new()));
    let url = server(
        json!(["operations", "events", "whoami", "auth", "audit"]),
        calls.clone(),
    )
    .await;
    let client = Client::connect(&url, None).await.unwrap();
    let mut view = json!({"op":"save_view","input":{"name":"Legacy","pinned":true,"search":{}}});
    let result = client
        .run(serde_json::from_value(view.clone()).unwrap())
        .await
        .unwrap();
    assert_eq!(result["id"], "old");
    view["input"]["shared_with"] = json!(["another-user"]);
    assert!(matches!(
        client.run(serde_json::from_value(view).unwrap()).await,
        Err(Error::Unsupported("shared views"))
    ));
    assert!(matches!(
        client.run(Operation::ListDashboards).await,
        Err(Error::Unsupported("dashboards"))
    ));
    let projects = client.run(Operation::ListProjects).await.unwrap();
    assert_eq!(projects[0]["prefix"], "LAB");
    let trace = calls.lock().unwrap();
    assert_eq!(trace.len(), 2);
    assert!(trace[0]["input"].get("shared_with").is_none());
    assert_eq!(trace[1]["op"], "list_projects");
}

#[tokio::test]
async fn missing_optional_capabilities_are_distinct_from_incompatible_handshakes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let url = server(json!(["operations", "whoami"]), trace.clone()).await;
    let client = Client::connect(&url, None).await.unwrap();
    assert!(matches!(
        client.subscribe().await,
        Err(Error::Unsupported("remote events"))
    ));
    assert!(matches!(
        client.manage(json!({"action":"list_credentials"})).await,
        Err(Error::Unsupported("credential management"))
    ));
    let url = server(json!(["operations", "whoami", "auth"]), trace.clone()).await;
    let client = Client::connect(&url, None).await.unwrap();
    assert!(matches!(
        client.manage(json!({"action":"search_audit"})).await,
        Err(Error::Unsupported("audit"))
    ));
    for features in [json!(["operations"]), json!(["whoami"])] {
        let url = server(features, trace.clone()).await;
        assert!(matches!(
            Client::connect(&url, None).await,
            Err(Error::Incompatible)
        ));
    }
    assert!(trace.lock().unwrap().is_empty());
}
