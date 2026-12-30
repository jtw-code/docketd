//! The only component that contacts the identity provider. Inputs, upstream
//! errors, identity claims and authorization URLs must never reach tracing.
#[path = "lifecycle.rs"]
mod lifecycle;
use anyhow::{anyhow, ensure, Context, Result};
use docketed_storage::auth::{OidcLogin, Role};
pub(super) use lifecycle::DeviceToken;
use openidconnect::{
    core::*, AccessTokenHash, AdditionalClaims, AuthorizationCode, AuthorizationCodeHash, Client,
    ClientId, ClientSecret, CsrfToken, EmptyExtraTokenFields, EndpointMaybeSet, EndpointNotSet,
    EndpointSet, HttpRequest, HttpResponse, IdTokenFields, IssuerUrl, Nonce, OAuth2TokenResponse,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, StandardErrorResponse,
    StandardTokenResponse, TokenResponse,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

#[derive(Debug, Deserialize, Serialize)]
struct Claims(BTreeMap<String, Value>);
impl AdditionalClaims for Claims {}

type Fields = IdTokenFields<
    Claims,
    EmptyExtraTokenFields,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJwsSigningAlgorithm,
>;
type RelyingParty = Client<
    Claims,
    CoreAuthDisplay,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJsonWebKey,
    CoreAuthPrompt,
    StandardErrorResponse<CoreErrorResponseType>,
    StandardTokenResponse<Fields, CoreTokenType>,
    CoreTokenIntrospectionResponse,
    CoreRevocableToken,
    CoreRevocationErrorResponse,
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub(super) issuer: String,
    pub(super) enforced: bool,
    client_id: String,
    client_secret_file: PathBuf,
    redirect_url: String,
    ca_file: Option<PathBuf>,
    group_claim: String,
    roles: BTreeMap<String, Role>,
    provision: bool,
    session_seconds: i64,
    refresh_key_file: Option<PathBuf>,
    directory: Option<lifecycle::Directory>,
    #[serde(default)]
    scopes: Vec<String>,
}

fn https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.port() != Some(0)
}
fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s.trim() == s && !s.chars().any(char::is_control)
}
impl Policy {
    fn validate(&self) -> Result<()> {
        let issuer = Url::parse(&self.issuer)
            .ok()
            .context("Invalid issuer URL")?;
        let redirect = Url::parse(&self.redirect_url)
            .ok()
            .context("Invalid redirect URL")?;
        ensure!(
            https(&issuer) && issuer.query().is_none(),
            "Expected an HTTPS issuer without query or fragment"
        );
        ensure!(
            https(&redirect)
                && redirect.query().is_none()
                && redirect.path() == "/api/v1/oidc/callback",
            "Expected an HTTPS redirect ending in /api/v1/oidc/callback"
        );
        ensure!(
            valid_name(&self.client_id)
                && valid_name(&self.group_claim)
                && !self.roles.is_empty()
                && self.roles.keys().all(|g| valid_name(g)),
            "Invalid client ID, group claim or role mapping"
        );
        ensure!(
            self.session_seconds >= 10,
            "Expected session_seconds of at least 10"
        );
        ensure!(
            self.scopes.iter().all(|s| valid_name(s)
                && s.is_ascii()
                && !s.contains([' ', '"', '\\'])
                && s != "openid"
                && s != "offline_access"),
            "Expected additional scope names without openid or offline_access"
        );
        Ok(())
    }
    fn role(&self, claims: &Claims) -> Option<Role> {
        // Reject the entire claim if even one entry is malformed.
        let groups = claims.0.get(&self.group_claim)?.as_array()?;
        let mut best = None;
        for group in groups {
            let name = group.as_str()?;
            if !valid_name(name) {
                return None;
            }
            match self.roles.get(name) {
                Some(Role::Admin) => best = Some(Role::Admin),
                Some(Role::Member) if best != Some(Role::Admin) => best = Some(Role::Member),
                Some(Role::Viewer) if best.is_none() => best = Some(Role::Viewer),
                _ => {}
            }
        }
        best
    }
}

pub(super) struct Provider {
    pub(super) policy: Policy,
    encryption: Option<ring::aead::LessSafeKey>,
    profile: String,
    http: reqwest::Client,
    secret: ClientSecret,
    cached: Mutex<Option<(Instant, Arc<RelyingParty>)>>,
}

pub(super) struct Challenge {
    client: Arc<RelyingParty>,
    nonce: Nonce,
    verifier: PkceCodeVerifier,
}

// Use the same HTTP stack as other workspace code. Validate *every* discovery,
// key set and token URL before sending, including endpoints in provider metadata.
async fn request(http: reqwest::Client, request: HttpRequest) -> std::io::Result<HttpResponse> {
    use std::io::Error;
    let request = reqwest::Request::try_from(request)
        .map_err(|_| Error::other("Invalid provider request"))?;
    if !https(request.url()) {
        return Err(Error::other("HTTPS required"));
    }
    let mut response = http
        .execute(request)
        .await
        .map_err(|_| Error::other("Provider unreachable"))?;
    let mut output = axum::http::Response::builder().status(response.status());
    *output.headers_mut().unwrap() = std::mem::take(response.headers_mut());
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Error::other("Provider response error"))?
    {
        if body.len() + chunk.len() > 1024 * 1024 {
            return Err(Error::other("Provider response too large"));
        }
        body.extend_from_slice(&chunk);
    }
    output
        .body(body)
        .map_err(|_| Error::other("Invalid provider response"))
}

impl Provider {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let policy: Policy = toml::from_str(
            &fs::read_to_string(path)
                .ok()
                .context("Cannot read OIDC configuration")?,
        )
        .map_err(|_| anyhow!("Invalid OIDC configuration. See docs/oidc.md"))?;
        policy.validate()?;
        let secret = fs::read_to_string(&policy.client_secret_file)
            .ok()
            .context("Cannot read OIDC client secret file")?;
        let secret = secret.trim_end_matches(['\n', '\r']);
        ensure!(
            !secret.is_empty() && !secret.chars().any(char::is_control),
            "Invalid OIDC client secret file"
        );
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            #[allow(
                deprecated,
                reason = "Keep the same provider as axum-server TLS and docketed-client"
            )]
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let mut http = reqwest::Client::builder()
            .tls_backend_rustls()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .referer(false)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12));
        if let Some(path) = &policy.ca_file {
            let pem = fs::read(path).ok().context("Cannot read OIDC CA file")?;
            let roots = reqwest::Certificate::from_pem_bundle(&pem)
                .ok()
                .filter(|r| !r.is_empty())
                .context("Expected PEM certificates in OIDC CA file")?;
            http = http.tls_certs_only(roots);
        }
        let (encryption, profile) = lifecycle::config(&policy, path)?;
        Ok(Self {
            profile,
            encryption,
            policy,
            secret: ClientSecret::new(secret.into()),
            http: http.build().ok().context("Cannot initialize OIDC TLS")?,
            cached: Mutex::new(None),
        })
    }
    async fn discover(&self) -> Result<Arc<RelyingParty>> {
        let mut cache = self.cached.lock().await;
        if let Some((time, client)) = &*cache {
            if time.elapsed() < Duration::from_secs(300) {
                return Ok(client.clone());
            }
        }
        let meta = CoreProviderMetadata::discover_async(
            IssuerUrl::new(self.policy.issuer.clone())?,
            &|req| request(self.http.clone(), req),
        )
        .await
        .map_err(|_| anyhow!("Discovery failed"))?;
        ensure!(
            https(meta.authorization_endpoint().url())
                && meta.token_endpoint().is_some_and(|t| https(t.url())),
            "HTTPS endpoints required"
        );
        let client = Arc::new(
            RelyingParty::from_provider_metadata(
                meta,
                ClientId::new(self.policy.client_id.clone()),
                Some(self.secret.clone()),
            )
            .set_redirect_uri(RedirectUrl::new(self.policy.redirect_url.clone())?),
        );
        *cache = Some((Instant::now(), client.clone()));
        Ok(client)
    }
    pub(super) async fn authorize(&self, state: String) -> Result<(String, Challenge)> {
        let client = self.discover().await?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut authorize = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                || CsrfToken::new(state),
                Nonce::new_random,
            )
            .set_pkce_challenge(challenge);
        for scope in &self.policy.scopes {
            authorize = authorize.add_scope(Scope::new(scope.clone()));
        }
        let (url, _, nonce) = authorize.url();
        Ok((
            url.into(),
            Challenge {
                client,
                nonce,
                verifier,
            },
        ))
    }
    pub(super) async fn exchange(
        &self,
        challenge: Challenge,
        code: String,
    ) -> Result<(OidcLogin, Option<DeviceToken>)> {
        let Challenge {
            client,
            nonce,
            verifier,
        } = challenge;
        let code = AuthorizationCode::new(code);
        let tokens = client
            .exchange_code(code.clone())?
            .set_pkce_verifier(verifier)
            .request_async(&|req| request(self.http.clone(), req))
            .await
            .map_err(|_| anyhow!("Exchange failed"))?;
        let login = self.validate_tokens(&client, &tokens, &nonce, Some(&code))?;
        let device = if self.encryption.is_some() {
            tokens.refresh_token().map(|token| DeviceToken {
                refresh: token.secret().clone(),
                nonce: nonce.secret().clone(),
            })
        } else {
            None
        };
        Ok((login, device))
    }
    fn validate_tokens(
        &self,
        client: &RelyingParty,
        tokens: &StandardTokenResponse<Fields, CoreTokenType>,
        nonce: &Nonce,
        code: Option<&AuthorizationCode>,
    ) -> Result<OidcLogin> {
        let token = tokens.id_token().context("Missing ID token")?;
        // Explicit asymmetric algorithm allowlist. Never accept a client-secret MAC.
        let verifier = client.id_token_verifier().set_allowed_algs([
            CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            CoreJwsSigningAlgorithm::EcdsaP256Sha256,
        ]);
        let claims = token.claims(&verifier, |actual: Option<&Nonce>| match actual {
            Some(n) if super::matches(n.secret(), nonce.secret()) => Ok(()),
            None if code.is_none() => Ok(()),
            _ => Err("Unexpected nonce".to_owned()),
        })?;
        ensure!(
            claims.issuer().as_str() == self.policy.issuer
                && claims.audiences().len() == 1
                && claims.audiences()[0].as_str() == self.policy.client_id
                && claims
                    .authorized_party()
                    .is_none_or(|azp| azp.as_str() == self.policy.client_id),
            "Unexpected token recipient"
        );
        if let Some(expected) = claims.access_token_hash() {
            ensure!(
                AccessTokenHash::from_token(
                    tokens.access_token(),
                    token.signing_alg()?,
                    token.signing_key(&verifier)?
                )? == *expected,
                "Access token mismatch"
            );
        }
        if let Some(expected) = claims.code_hash() {
            ensure!(
                AuthorizationCodeHash::from_code(
                    code.context("Unexpected code hash on refresh")?,
                    token.signing_alg()?,
                    token.signing_key(&verifier)?
                )? == *expected,
                "Authorization code mismatch"
            );
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        if let Some(not_before) = claims.additional_claims().0.get("nbf") {
            ensure!(
                not_before.as_i64().is_some_and(|ts| ts <= now),
                "Token not yet valid"
            );
        }
        let issued_at = claims.issue_time().timestamp();
        let expires_at = claims
            .expiration()
            .timestamp()
            .min(issued_at.saturating_add(self.policy.session_seconds))
            .min(now.saturating_add(self.policy.session_seconds));
        ensure!(
            (now - 300..=now + 30).contains(&issued_at)
                && expires_at > now
                && expires_at > issued_at,
            "Invalid token lifetime"
        );
        let subject = claims.subject().as_str().to_owned();
        ensure!(
            valid_name(&subject) && subject.is_ascii() && subject.len() <= 255,
            "Invalid subject"
        );
        let name = claims
            .preferred_username()
            .map(|s| s.as_str())
            .filter(|s| valid_name(s))
            .unwrap_or("SSO user")
            .to_owned();
        Ok(OidcLogin {
            issuer: self.policy.issuer.clone(),
            subject,
            name,
            issued_at,
            expires_at,
            role: self.policy.role(claims.additional_claims()),
            provision: self.policy.provision,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn policy() -> Policy {
        toml::from_str(
            r#"
issuer = "https://identity.example.org/realm"
client_id = "docketd"
client_secret_file = "/run/secret"
redirect_url = "https://tickets.example.org/api/v1/oidc/callback"
group_claim = "team"
provision = true
enforced = true
session_seconds = 600
[roles]
engineering = "member"
operators = "admin"
support = "viewer"
"#,
        )
        .unwrap()
    }

    #[test]
    fn exact_memberships_only_and_malformed_claims_fail_closed() {
        let policy = policy();
        for (groups, expected) in [
            (json!(["support"]), Some(Role::Viewer)),
            (json!(["support", "engineering"]), Some(Role::Member)),
            (
                json!(["support", "operators", "engineering"]),
                Some(Role::Admin),
            ),
            (json!(["operators", false]), None),
            (json!(["OPERATORS"]), None),
            (json!("operators"), None),
            (json!(["operators "]), None),
            (json!([]), None),
            (Value::Null, None),
        ] {
            let payload = json!({"iss":"https://identity.example.org/realm","sub":"alice","aud":"docketd","iat":123,"exp":456,"team":groups,"preferred_username":"Alice"});
            let claims: openidconnect::IdTokenClaims<Claims, CoreGenderClaim> =
                serde_json::from_value(payload).unwrap();
            assert_eq!(policy.role(claims.additional_claims()), expected);
        }
        assert_eq!(policy.role(&Claims(BTreeMap::new())), None);
    }

    #[test]
    fn refuse_insecure_or_ambiguous_endpoints_and_policy() {
        assert!(policy().validate().is_ok());
        for url in [
            "http://identity.invalid",
            "https://user:secret@identity.invalid",
            "https://identity.invalid?foo",
            "https://identity.invalid/#fragment",
        ] {
            let mut p = policy();
            p.issuer = url.into();
            assert!(p.validate().is_err());
        }
        let mut p = policy();
        p.redirect_url.push_str("?next=elsewhere");
        assert!(p.validate().is_err());
        let mut p = policy();
        p.session_seconds = 9;
        assert!(p.validate().is_err());
        let mut p = policy();
        p.scopes.push("offline_access".into());
        assert!(p.validate().is_err());
        let mut p = policy();
        p.roles.clear();
        assert!(p.validate().is_err());
    }
}
