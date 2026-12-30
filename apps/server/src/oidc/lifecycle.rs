//! The directory and device workers have independent clocks. Neither uses
//! the other one's credential. Only verified observations reach storage.
use super::*;
use docketed_storage::auth::{AuthStore, SyncAction, SyncJob};
use futures_util::{stream, StreamExt};
use openidconnect::RefreshToken;
use ring::aead::{Aad, LessSafeKey, Nonce as Iv, UnboundKey, AES_256_GCM};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Directory {
    users_url: String,
    client_id: String,
    client_secret_file: PathBuf,
    #[serde(default = "interval")]
    interval_seconds: i64,
    #[serde(default = "freshness")]
    freshness_seconds: i64,
}
fn interval() -> i64 {
    60
}
fn freshness() -> i64 {
    300
}
#[derive(Serialize, Deserialize)]
pub(in crate::oidc) struct DeviceToken {
    pub(super) refresh: String,
    pub(super) nonce: String,
}

pub(super) fn config(p: &Policy, path: &Path) -> Result<(Option<LessSafeKey>, String)> {
    if let Some(d) = &p.directory {
        let u = Url::parse(&d.users_url)?;
        let (base, realm) = p
            .issuer
            .rsplit_once("/realms/")
            .context("Expected a Keycloak realm issuer")?;
        let users = format!("{base}/admin/realms/{realm}/users");
        ensure!(
            https(&u) && !realm.is_empty() && !realm.contains('/') && d.users_url == users
            && d.interval_seconds > 0 && d.freshness_seconds > d.interval_seconds
            && valid_name(&d.client_id) && d.client_id != p.client_id,
            "Expected a separate directory reader for this Keycloak realm and a freshness window longer than the polling interval"
        );
        ensure!(
            d.client_secret_file.is_file(),
            "Missing directory client secret"
        );
    }
    let mut profile = ring::digest::Context::new(&ring::digest::SHA256);
    profile.update(&fs::read(path)?);
    let key = if let Some(file) = &p.refresh_key_file {
        let bytes = fs::read(file).context("Cannot read refresh key")?;
        profile.update(&bytes);
        Some(LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &bytes)
                .map_err(|_| anyhow!("Expected a 32-byte refresh encryption key"))?,
        ))
    } else {
        None
    };
    let profile = profile
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((key, profile))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
impl Provider {
    fn aad(&self, id: &str, subject: &str) -> Result<Aad<Vec<u8>>> {
        Ok(Aad::from(serde_json::to_vec(&(
            &self.profile,
            id,
            subject,
        ))?))
    }
    fn seal(&self, id: &str, subject: &str, device: DeviceToken) -> Result<Vec<u8>> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| anyhow!("Randomness unavailable"))?;
        let mut bytes = serde_json::to_vec(&device)?;
        self.encryption
            .as_ref()
            .context("Refresh unavailable")?
            .seal_in_place_append_tag(
                Iv::assume_unique_for_key(nonce),
                self.aad(id, subject)?,
                &mut bytes,
            )
            .map_err(|_| anyhow!("Credential storage unavailable"))?;
        Ok([&nonce[..], &bytes].concat())
    }
    pub(in crate::oidc) fn attach(
        &self,
        auth: &dyn AuthStore,
        id: &str,
        subject: &str,
        device: DeviceToken,
    ) -> Result<()> {
        let sealed = self.seal(id, subject, device)?;
        auth.oidc_sync(SyncAction::Attach {
            credential: id.into(),
            sealed,
        })
    }
    async fn renew(&self, auth: &dyn AuthStore, job: SyncJob) -> Result<()> {
        let (credential, mut sealed) = job.device.context("Missing session")?;
        let (iv, cipher) = sealed.split_at_mut_checked(12).context("Invalid session")?;
        let device: DeviceToken = serde_json::from_slice(
            self.encryption
                .as_ref()
                .context("Refresh unavailable")?
                .open_in_place(
                    Iv::try_assume_unique_for_key(iv).map_err(|_| anyhow!("Invalid session"))?,
                    self.aad(&credential, &job.subject)?,
                    cipher,
                )
                .map_err(|_| anyhow!("Invalid session"))?,
        )?;
        let client = self.discover().await?;
        let token = RefreshToken::new(device.refresh);
        let result = client
            .exchange_refresh_token(&token)?
            .request_async(&|req| request(self.http.clone(), req))
            .await;
        let tokens = match result {
            Ok(t) => t,
            Err(openidconnect::RequestTokenError::ServerResponse(e))
                if e.error() == &CoreErrorResponseType::InvalidGrant =>
            {
                return auth.oidc_sync(SyncAction::End { credential });
            }
            Err(_) => return Err(anyhow!("Renewal unavailable")),
        };
        let nonce = Nonce::new(device.nonce);
        let claims = match self.validate_tokens(&client, &tokens, &nonce, None) {
            Ok(v) if v.subject == job.subject => v,
            _ => return auth.oidc_sync(SyncAction::End { credential }),
        };
        let renewed = DeviceToken {
            refresh: tokens.refresh_token().unwrap_or(&token).secret().clone(),
            nonce: nonce.secret().clone(),
        };
        let sealed = self.seal(&credential, &job.subject, renewed)?;
        auth.oidc_sync(SyncAction::Renew {
            credential,
            sealed,
            claims,
        })
    }
    pub(in crate::oidc) fn start_workers(self: &Arc<Self>, auth: Arc<dyn AuthStore>) -> Result<()> {
        if self.encryption.is_none() && self.policy.directory.is_none() {
            return auth.configure_oidc(Some(&self.policy.issuer), self.policy.enforced);
        }
        auth.oidc_sync(SyncAction::Configure {
            issuer: self.policy.issuer.clone(),
            enforced: self.policy.enforced,
            profile: self.profile.clone(),
            freshness: self
                .policy
                .directory
                .as_ref()
                .map_or(0, |d| d.freshness_seconds),
        })?;
        if self.encryption.is_some() {
            let provider = self.clone();
            let auth = auth.clone();
            tokio::spawn(async move {
                let mut delay = 1;
                loop {
                    if let Ok(jobs) = auth.oidc_jobs(true) {
                        let errors = stream::iter(jobs)
                            .map(|job| provider.renew(&*auth, job))
                            .buffer_unordered(8)
                            .filter(|r| std::future::ready(r.is_err()))
                            .count()
                            .await;
                        delay = if errors > 0 { (delay * 2).min(10) } else { 1 };
                    }
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                }
            });
        }
        if let Some(dir) = &self.policy.directory {
            let provider = self.clone();
            let interval = Duration::from_secs(dir.interval_seconds as u64);
            tokio::spawn(async move {
                loop {
                    if provider.sync_directory(&*auth).await.is_err() {
                        tracing::warn!(target:"docketed",event="directory_unavailable");
                    }
                    tokio::time::sleep(interval).await;
                }
            });
        }
        Ok(())
    }

    async fn sync_directory(&self, auth: &dyn AuthStore) -> Result<()> {
        let d = self.policy.directory.as_ref().context("No directory")?;
        let jobs = auth.oidc_jobs(false)?;
        if jobs.is_empty() {
            return Ok(());
        }
        let secret = fs::read_to_string(&d.client_secret_file)?;
        let url = format!("{}/protocol/openid-connect/token", self.policy.issuer);
        let response = self
            .http
            .post(url)
            .basic_auth(&d.client_id, Some(secret.trim_end()))
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await?;
        let body = json_response(response).await?;
        let token = body["access_token"]
            .as_str()
            .context("Directory unavailable")?;
        let failures = stream::iter(jobs)
            .map(|job| self.check_owner(auth, d, token, job.subject))
            .buffer_unordered(8)
            .filter(|r| std::future::ready(r.is_err()))
            .count()
            .await;
        ensure!(failures == 0, "Directory partial failure");
        Ok(())
    }
    async fn check_owner(
        &self,
        auth: &dyn AuthStore,
        d: &Directory,
        token: &str,
        subject: String,
    ) -> Result<()> {
        // This adapter requires an issuer whose subjects are directory UUIDs.
        ensure!(
            subject
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
            "Unsupported directory subject"
        );
        let url = format!("{}/{}", d.users_url.trim_end_matches('/'), subject);
        let checked = now();
        let response = self.http.get(&url).bearer_auth(token).send().await?;
        let role = if response.status() == reqwest::StatusCode::NOT_FOUND {
            None
        } else {
            let user = json_response(response).await?;
            ensure!(
                user["id"].as_str() == Some(&subject),
                "Directory subject mismatch"
            );
            if user["enabled"].as_bool().context("Missing enabled field")? {
                let groups = json_response(
                    self.http
                        .get(format!("{url}/groups?max=1001"))
                        .bearer_auth(token)
                        .send()
                        .await?,
                )
                .await?;
                let groups = groups
                    .as_array()
                    .filter(|g| g.len() <= 1000)
                    .context("Unusable group list")?;
                let names = groups
                    .iter()
                    .map(|g| {
                        g["name"]
                            .as_str()
                            .filter(|name| valid_name(name))
                            .map(|s| Value::String(s.into()))
                            .context("Invalid group")
                    })
                    .collect::<Result<Vec<_>>>()?;
                self.policy.role(&Claims(BTreeMap::from([(
                    self.policy.group_claim.clone(),
                    Value::Array(names),
                )])))
            } else {
                None
            }
        };
        auth.oidc_sync(SyncAction::Reconcile {
            subject,
            checked,
            role,
        })
    }
}

async fn json_response(mut response: reqwest::Response) -> Result<Value> {
    ensure!(response.status().is_success(), "Directory unavailable");
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 1024 * 1024,
            "Oversized directory response"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}
