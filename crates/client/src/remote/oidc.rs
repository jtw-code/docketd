//! The system browser sees only a public locator. The secret that binds
//! completion to this device is sent only to the original HTTPS origin.
use super::{
    encode, transport_error, validate_endpoint, Error, Result, StatusCode, Transport, REQUEST,
};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

// No Debug, Clone or Serialize. Keep both the transport and exchange private.
pub struct BrowserSignIn {
    transport: Transport,
    flow: String,
    proof: String,
    deadline: Instant,
}

fn hex(value: &Value, field: &str) -> Result<String> {
    value[field]
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .map(str::to_owned)
        .ok_or(Error::InvalidResponse)
}

fn origin(base: &str) -> Result<String> {
    let origin = validate_endpoint(base)?;
    // Restrict strings passed to the platform launcher even more than URLs
    // accepted by the HTTP client. International host names are now punycode.
    let host = origin
        .strip_prefix("https://")
        .ok_or(Error::InvalidEndpoint)?;
    if !host
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c))
    {
        return Err(Error::InvalidEndpoint);
    }
    Ok(origin)
}

impl BrowserSignIn {
    pub async fn start(base: &str) -> Result<Self> {
        let transport = Transport::new(&origin(base)?, None)?;
        Self::begin(transport).await
    }

    async fn begin(transport: Transport) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(300);
        let request = transport
            .http
            .post(format!("{}/api/v1/oidc/start", transport.endpoint));
        let value = transport.send_json(request).await?;
        let flow = hex(&value, "flow")?;
        let proof = hex(&value, "secret")?;
        if flow == proof {
            return Err(Error::InvalidResponse);
        }
        Ok(Self {
            transport,
            flow,
            proof,
            deadline,
        })
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn authorize_url(&self) -> String {
        format!(
            "{}/api/v1/oidc/authorize?flow={}",
            self.transport.endpoint, self.flow
        )
    }

    pub async fn cancel(self) -> Result<()> {
        let body = encode(&json!({"flow":self.flow,"secret":self.proof}))?;
        let response = self
            .transport
            .request("oidc/cancel", Some(body))
            .timeout(REQUEST)
            .send()
            .await
            .map_err(transport_error)?;
        if response.status() != StatusCode::NO_CONTENT {
            return Err(Error::Http(response.status().as_u16()));
        }
        Ok(())
    }

    /// Consumes the pending attempt, including on transport or code failure.
    /// The caller must verify the session with Client::connect before saving.
    pub async fn finish(self, code: &str) -> Result<String> {
        let result = self.exchange(code).await;
        if result.is_err() {
            let _ = self.cancel().await;
        }
        result
    }

    async fn exchange(&self, code: &str) -> Result<String> {
        if Instant::now() >= self.deadline {
            return Err(Error::Timeout);
        }
        if code.len() != 32 || !code.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::InvalidCredential);
        }
        let body = encode(
            &json!({"flow":self.flow,"secret":self.proof,"code":code.to_ascii_lowercase()}),
        )?;
        let value = self.transport.json("oidc/finish", Some(body)).await?;
        let session = hex(&value, "secret")?;
        if session == self.flow || session == self.proof {
            return Err(Error::InvalidResponse);
        }
        Ok(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Bytes, http::HeaderMap, response::Redirect, routing::post, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[test]
    fn browser_requires_an_https_origin_and_lower_hex_locators() {
        for origin_url in [
            "http://127.0.0.1:47831",
            "https://host/path",
            "https://user:pass@host",
            "file:///tmp",
            "https://host?x=y",
            "https://host#x",
            "https://host&x",
            "https://;echo",
            "https://host\\evil",
        ] {
            assert!(origin(origin_url).is_err());
        }
        assert_eq!(
            origin("HTTPS://TEST.EXAMPLE:443/").unwrap(),
            "https://test.example"
        );
        for bad in [
            "b".repeat(63),
            "c".repeat(65),
            "A".repeat(64),
            "f".repeat(62) + "&x",
        ] {
            assert!(hex(&json!({"flow":bad}), "flow").is_err());
        }
    }

    #[tokio::test]
    async fn single_use_body_only_exchange_cancellation_expiry_and_redirects() {
        let cancels = Arc::new(AtomicUsize::new(0));
        let finishes = Arc::new(AtomicUsize::new(0));
        let cancel_counter = cancels.clone();
        let finish_counter = finishes.clone();
        let routes=Router::new()
            .route("/api/v1/oidc/start",post(|headers:HeaderMap,body:Bytes|async move{
                assert!(body.is_empty()&&!headers.contains_key("authorization"));
                Json(json!({"flow":"a".repeat(64),"secret":"b".repeat(64),"url":"https://other.test"}))
            }))
            .route("/api/v1/oidc/finish",post(move |Json(body):Json<Value>|async move{
                assert!(body==json!({"flow":"a".repeat(64),"secret":"b".repeat(64),"code":"c".repeat(32)}));
                finish_counter.fetch_add(1,Ordering::SeqCst);
                Json(json!({"secret":"d".repeat(64)}))
            }))
            .route("/api/v1/oidc/cancel",post(move |Json(body):Json<Value>|async move{
                assert!(body==json!({"flow":"a".repeat(64),"secret":"b".repeat(64)}));
                cancel_counter.fetch_add(1,Ordering::SeqCst);
                StatusCode::NO_CONTENT
            }))
            .route("/redirect/api/v1/oidc/start",post(||async{Redirect::temporary("/api/v1/oidc/start")}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, routes).await.unwrap();
        });
        // Only inject the private test transport below the HTTPS-only entrypoint.
        assert!(matches!(
            BrowserSignIn::start(&url).await,
            Err(Error::InvalidEndpoint)
        ));
        let begin = || BrowserSignIn::begin(Transport::new(&url, None).unwrap());
        let login = begin().await.unwrap();
        assert!(
            login.authorize_url() == format!("{url}/api/v1/oidc/authorize?flow={}", "a".repeat(64))
        );
        assert!(login.finish(&"C".repeat(32)).await.unwrap() == "d".repeat(64));
        begin().await.unwrap().cancel().await.unwrap();
        let mut expired = begin().await.unwrap();
        expired.deadline = Instant::now();
        assert!(matches!(
            expired.finish(&"c".repeat(32)).await,
            Err(Error::Timeout)
        ));
        assert!(begin().await.unwrap().finish("invalid").await.is_err());
        assert_eq!(cancels.load(Ordering::SeqCst), 3);
        assert_eq!(finishes.load(Ordering::SeqCst), 1);
        let mut transport = Transport::new(&url, None).unwrap();
        transport.endpoint.push_str("/redirect");
        assert!(matches!(
            BrowserSignIn::begin(transport).await,
            Err(Error::Http(307))
        ));
        server.abort();
    }
}
