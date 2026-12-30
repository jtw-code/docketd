//! Sign-in state is deliberately process-local. The browser sees only a flow
//! handle, a browser-bound authorization and a one-time handoff code. The
//! desktop must independently present the start secret to finish sign-in.
mod provider;
use crate::{config::Settings, telemetry::Correlation};
use axum::{
    extract::{DefaultBodyLimit, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use docketed_storage::auth::{AuthStore, OidcLogin};
use provider::{Challenge, Provider};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

const TTL: Duration = Duration::from_secs(300);
const LIMIT: usize = 256;
struct Pending {
    created: Instant,
    secret: String,
    stage: Stage,
    device: Option<provider::DeviceToken>,
    port: Option<u16>,
}
enum Stage {
    Started,
    Busy,
    Browser {
        state: String,
        cookie: String,
        challenge: Challenge,
    },
    Ready {
        code: String,
        login: OidcLogin,
    },
}
struct Login {
    provider: Arc<Provider>,
    auth: Arc<dyn AuthStore>,
    flows: Mutex<HashMap<String, Pending>>,
}
type Context = State<Arc<Login>>;
impl Login {
    fn active(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, Pending>>, Failure> {
        let mut flows = self.flows.lock().map_err(|_| Failure)?;
        flows.retain(|_, v| v.created.elapsed() < TTL);
        Ok(flows)
    }
}
struct Failure;
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            "Sign-in expired, cancelled or denied. Return to docketed and start again.",
        )
            .into_response()
    }
}
fn random<const N: usize>() -> Result<String, Failure> {
    let mut data = [0; N];
    getrandom::fill(&mut data).map_err(|_| Failure)?;
    Ok(data.iter().map(|b| format!("{b:02x}")).collect())
}
fn matches(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

pub(crate) fn router(settings: &Settings, auth: Arc<dyn AuthStore>) -> anyhow::Result<Router> {
    let provider = settings
        .oidc_config
        .as_deref()
        .map(Provider::load)
        .transpose()?;
    let Some(provider) = provider else {
        auth.configure_oidc(None, false)?;
        return Ok(Router::new());
    };
    let provider = Arc::new(provider);
    provider.start_workers(auth.clone())?;
    Ok(Router::new()
        .route("/api/v1/oidc/start", post(start))
        .route("/api/v1/oidc/authorize", get(authorize))
        .route("/api/v1/oidc/callback", get(callback))
        .route("/api/v1/oidc/finish", post(finish))
        .route("/api/v1/oidc/cancel", post(cancel))
        .layer(DefaultBodyLimit::max(2048))
        .with_state(Arc::new(Login {
            provider,
            auth,
            flows: Mutex::new(HashMap::new()),
        })))
}
async fn start(State(login): Context) -> Result<Response, Failure> {
    let flow = random::<32>()?;
    let secret = random::<32>()?;
    let mut flows = login.active()?;
    if flows.len() >= LIMIT {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    flows.insert(
        flow.clone(),
        Pending {
            created: Instant::now(),
            secret: secret.clone(),
            stage: Stage::Started,
            device: None,
            port: None,
        },
    );
    Ok(Json(json!({"flow":flow,"secret":secret,"loopback":true})).into_response())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorize {
    flow: String,
    port: Option<u16>,
}
async fn authorize(
    State(login): Context,
    query: Result<Query<Authorize>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Failure> {
    let Query(Authorize { flow, port }) = query.map_err(|_| Failure)?;
    {
        let mut flows = login.active()?;
        let current = flows.get_mut(&flow).ok_or(Failure)?;
        if !matches!(current.stage, Stage::Started) {
            return Err(Failure);
        }
        current.port = port.filter(|p| *p >= 1024);
        current.stage = Stage::Busy;
    }
    let state = random::<32>()?;
    let (url, challenge) = login
        .provider
        .authorize(state.clone())
        .await
        .map_err(|_| Failure)?;
    let cookie = random::<32>()?;
    let set = format!(
        "__Host-docketd-{flow}={cookie}; Path=/; Max-Age=300; HttpOnly; Secure; SameSite=Lax"
    );
    login.active()?.get_mut(&flow).ok_or(Failure)?.stage = Stage::Browser {
        state,
        cookie,
        challenge,
    };
    Ok(([(header::SET_COOKIE, set)], Redirect::to(&url)).into_response())
}

#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
    iss: Option<String>,
}
fn cookie_ok(headers: &HeaderMap, flow: &str, expected: &str) -> bool {
    let key = format!("__Host-docketd-{flow}");
    let mut cookies = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .filter(|(k, _)| *k == key);
    cookies.next().is_some_and(|(_, v)| matches(v, expected)) && cookies.next().is_none()
}
fn take_challenge(
    flows: &mut HashMap<String, Pending>,
    headers: &HeaderMap,
    state: &str,
) -> Result<(String, Challenge), Failure> {
    let (flow, pending) = flows
        .iter_mut()
        .find(|(flow, p)| {
            let Stage::Browser {
                state: expected,
                cookie,
                ..
            } = &p.stage
            else {
                return false;
            };
            matches(expected, state) && cookie_ok(headers, flow, cookie)
        })
        .ok_or(Failure)?;
    let Stage::Browser { challenge, .. } = std::mem::replace(&mut pending.stage, Stage::Busy)
    else {
        return Err(Failure);
    };
    Ok((flow.clone(), challenge))
}
async fn callback(
    State(login): Context,
    Extension(id): Extension<Correlation>,
    headers: HeaderMap,
    query: Result<Query<Callback>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Failure> {
    let Query(input) = query.map_err(|_| Failure)?;
    let (flow, challenge) = take_challenge(&mut *login.active()?, &headers, &input.state)?;
    if input.error.is_some()
        || input
            .iss
            .is_some_and(|value| value != login.provider.policy.issuer)
    {
        login.active()?.remove(&flow);
        return Err(Failure);
    }
    let provider_code = input
        .code
        .filter(|c| !c.is_empty() && c.len() <= 8192)
        .ok_or(Failure)?;
    let (claims, device) = login
        .provider
        .exchange(challenge, provider_code)
        .await
        .map_err(|_| Failure)?;
    if claims.role.is_none() {
        // Apply a verified denial even if the desktop never attempts finish.
        login.active()?.remove(&flow);
        let auth = login.auth.clone();
        let _ = tokio::task::spawn_blocking(move || auth.oidc_login(claims, Some(id.0))).await;
        return Err(Failure);
    }
    let code = random::<16>()?;
    let mut flows = login.active()?;
    let pending = flows.get_mut(&flow).ok_or(Failure)?;
    // The v0.1.3 desktop listens on this path. Keep mixed-version logins working.
    let handoff=pending.port.map(|port|format!(r#"<meta http-equiv="refresh" content="1;url=http://127.0.0.1:{port}/docketd/{flow}/{code}">"#)).unwrap_or_default();
    pending.device = device;
    pending.stage = Stage::Ready {
        code: code.clone(),
        login: claims,
    };
    let clear =
        format!("__Host-docketd-{flow}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Lax");
    let page=Html(format!("<!doctype html><html lang=en><meta charset=utf-8>{handoff}<title>Return to docketed</title><h1>Return to docketed</h1><p>If the app does not return automatically, paste this single-use code into the desktop app where you started sign-in.</p><p><code>{code}</code></p><p>Never send this code to anyone. If you did not start sign-in, close this page.</p></html>"));
    Ok(([(header::SET_COOKIE, clear)], page).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finish {
    flow: String,
    secret: String,
    code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    flow: String,
    secret: String,
}

fn consume(
    flows: &mut HashMap<String, Pending>,
    flow: &str,
    secret: &str,
    code: &str,
) -> Result<(OidcLogin, Option<provider::DeviceToken>), Failure> {
    if !flows.get(flow).is_some_and(|p| {
        matches(&p.secret, secret) && matches!(&p.stage,Stage::Ready{code:c,..} if matches(c,code))
    }) {
        return Err(Failure);
    }
    let pending = flows.remove(flow).ok_or(Failure)?;
    let Stage::Ready { login, .. } = pending.stage else {
        return Err(Failure);
    };
    Ok((login, pending.device))
}
async fn finish(
    State(login): Context,
    Extension(id): Extension<Correlation>,
    body: Result<Json<Finish>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Failure> {
    let Json(input) = body.map_err(|_| Failure)?;
    let (claims, device) = consume(
        &mut *login.active()?,
        &input.flow,
        &input.secret,
        &input.code,
    )?;
    let auth = login.auth.clone();
    let provider = login.provider.clone();
    let credentials = tokio::task::spawn_blocking(move || {
        let subject = claims.subject.clone();
        let result = auth.oidc_login(claims, Some(id.0))?;
        if let Some(device) = device {
            let credential = result["id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("No session"))?;
            provider.attach(&*auth, credential, &subject, device)?;
        }
        Ok::<_, anyhow::Error>(result)
    })
    .await
    .map_err(|_| Failure)?
    .map_err(|_| Failure)?;
    Ok(Json(credentials).into_response())
}

async fn cancel(
    State(login): Context,
    body: Result<Json<Cancel>, axum::extract::rejection::JsonRejection>,
) -> Result<StatusCode, Failure> {
    let Json(input) = body.map_err(|_| Failure)?;
    let mut flows = login.active()?;
    if flows
        .get(&input.flow)
        .is_some_and(|p| matches(&p.secret, &input.secret))
    {
        flows.remove(&input.flow);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_session_cookie_must_be_unique_and_bound_to_flow() {
        let mut h = HeaderMap::new();
        assert!(!cookie_ok(&h, "id", "proof"));
        h.append(
            header::COOKIE,
            "other=any; __Host-docketd-id=proof".parse().unwrap(),
        );
        assert!(cookie_ok(&h, "id", "proof"));
        assert!(!cookie_ok(&h, "x", "proof"));
        assert!(!cookie_ok(&h, "id", "other"));
        h.append(header::COOKIE, "__Host-docketd-id=proof".parse().unwrap());
        assert!(!cookie_ok(&h, "id", "proof"));
    }
    #[test]
    fn callback_code_and_secret_are_both_required_and_single_use() {
        let claims = OidcLogin {
            issuer: "issuer".into(),
            subject: "alice".into(),
            name: "Alice".into(),
            role: Some(docketed_storage::auth::Role::Member),
            provision: true,
            issued_at: 1,
            expires_at: 2,
        };
        let p = Pending {
            created: Instant::now(),
            secret: "secret".into(),
            device: None,
            port: None,
            stage: Stage::Ready {
                code: "code".into(),
                login: claims,
            },
        };
        let mut flows = HashMap::from([("flow".to_string(), p)]);
        assert!(consume(&mut flows, "flow", "secret", "other").is_err());
        assert!(consume(&mut flows, "flow", "wrong", "code").is_err());
        assert!(consume(&mut flows, "other", "secret", "code").is_err());
        assert!(consume(&mut flows, "flow", "secret", "code").is_ok());
        assert!(consume(&mut flows, "flow", "secret", "code").is_err());
    }
}
