//! Only display metadata, endpoint, identity and an opaque slot go in the
//! profile file. Every secret is scoped to the workspace AND canonical origin.
use crate::validate_endpoint;
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::PathBuf};
use uuid::Uuid;

pub trait Vault: Send + Sync {
    fn put(&self, slot: &str, secret: &str) -> Result<(), String>;
    fn get(&self, slot: &str) -> Result<String, String>;
    fn remove(&self, slot: &str) -> Result<(), String>;
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pairing {
    pub agent: String,
    pub digest: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub signed_out: bool,
    #[serde(default)]
    pub agents: Vec<Pairing>,
    pub id: String,
    pub name: String,
    pub endpoint: String,
    pub actor_id: String,
    // Changing slots invalidates connections established using older secrets.
    pub slot: String,
}

impl Profile {
    fn account(&self) -> String {
        format!("{}.{}", self.id, self.slot)
    }
    fn check(&self) -> Result<(), String> {
        const BAD: &str = "Invalid workspace metadata. Check the connection settings.";
        if Uuid::parse_str(&self.id).is_err()
            || Uuid::parse_str(&self.slot).is_err()
            || self.name.trim() != self.name
            || self.name.is_empty()
            || self.name.len() > 80
            || self.name.chars().any(char::is_control)
            || self.name.eq_ignore_ascii_case("local")
            || self.actor_id.len() != 32
            || !self.actor_id.bytes().all(|c| c.is_ascii_hexdigit())
            || !validate_endpoint(&self.endpoint).is_ok_and(|value| value == self.endpoint)
        {
            return Err(BAD.into());
        }
        for (index, agent) in self.agents.iter().enumerate() {
            if agent.agent.len() != 32
                || !agent.agent.bytes().all(|c| c.is_ascii_hexdigit())
                || agent.digest.len() != 64
                || !agent.digest.bytes().all(|c| c.is_ascii_hexdigit())
                || self.agents[..index]
                    .iter()
                    .any(|v| v.agent == agent.agent || v.digest == agent.digest)
            {
                return Err("Invalid or duplicate agent connection".into());
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    endpoint: String,
    actor_id: String,
    token: String,
}
pub struct Profiles<V> {
    file: PathBuf,
    vault: V,
}

impl<V: Vault> Profiles<V> {
    pub fn new(file: PathBuf, vault: V) -> Self {
        Self { file, vault }
    }
    pub fn list(&self) -> Result<Vec<Profile>, String> {
        let raw = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(_) => return Err("Cannot read workspace settings".into()),
        };
        let profiles: Vec<Profile> =
            serde_json::from_slice(&raw).map_err(|_| "Invalid workspace settings file")?;
        for (n, p) in profiles.iter().enumerate() {
            p.check()?;
            if profiles[..n]
                .iter()
                .any(|old| old.id == p.id || old.name.eq_ignore_ascii_case(&p.name))
            {
                return Err("Duplicate workspace ID or name".into());
            }
        }
        Ok(profiles)
    }
    fn persist(&self, profiles: &[Profile]) -> Result<(), String> {
        let save = || -> std::io::Result<()> {
            let parent = self.file.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer(&mut temp, &profiles)?;
            temp.flush()?;
            temp.as_file().sync_all()?;
            temp.persist(&self.file)?;
            Ok(())
        };
        save().map_err(|_| "Cannot save workspace settings".into())
    }
    pub fn lookup(&self, id: &str) -> Result<Profile, String> {
        self.list()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "Workspace no longer exists".into())
    }
    pub fn credential(&self, profile: &Profile) -> Result<String, String> {
        profile.check()?;
        if profile.signed_out {
            return Err("Sign in again to reconnect this workspace".into());
        }
        let raw = self.vault.get(&profile.account())?;
        let stored: Stored =
            serde_json::from_str(&raw).map_err(|_| "Re-enter the workspace credential")?;
        if stored.endpoint != profile.endpoint || stored.actor_id != profile.actor_id {
            return Err(
                "Stored credential belongs to a different workspace. Re-enter the credential."
                    .into(),
            );
        }
        Ok(stored.token)
    }
    // Caller verifies the connection and effective actor before saving.
    // Fresh vault slot lets a failed write leave the old profile intact.
    pub fn save(
        &self,
        previous: Option<&Profile>,
        name: &str,
        endpoint: &str,
        actor_id: &str,
        token: &str,
    ) -> Result<Profile, String> {
        self.save_as(previous, name, endpoint, actor_id, token, false)
    }

    pub fn save_session(
        &self,
        previous: Option<&Profile>,
        name: &str,
        endpoint: &str,
        actor_id: &str,
        token: &str,
    ) -> Result<Profile, String> {
        self.save_as(previous, name, endpoint, actor_id, token, true)
    }

    fn save_as(
        &self,
        previous: Option<&Profile>,
        name: &str,
        endpoint: &str,
        actor_id: &str,
        token: &str,
        browser: bool,
    ) -> Result<Profile, String> {
        if token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Enter a valid workspace credential".into());
        }
        let mut list = self.list()?;
        let endpoint = validate_endpoint(endpoint).map_err(|e| e.to_string())?;
        if let Some(old) = previous {
            if !list.contains(old) {
                return Err("Workspace settings changed. Reload and try again.".into());
            }
            if old.actor_id != actor_id || old.endpoint != endpoint {
                return Err("Create a new connection for a different server or identity. This keeps your drafts separate.".into());
            }
            list.retain(|p| p.id != old.id);
        }
        let p = Profile {
            browser,
            signed_out: false,
            agents: previous.map(|p| p.agents.clone()).unwrap_or_default(),
            id: previous
                .map(|p| p.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: name.trim().into(),
            endpoint,
            actor_id: actor_id.into(),
            slot: Uuid::new_v4().to_string(),
        };
        p.check()?;
        if list
            .iter()
            .any(|other| other.name.eq_ignore_ascii_case(&p.name))
        {
            return Err("Choose a unique workspace name".into());
        }
        let stored = serde_json::to_string(&Stored {
            endpoint: p.endpoint.clone(),
            actor_id: p.actor_id.clone(),
            token: token.into(),
        })
        .map_err(|_| "Cannot encode credential")?;
        self.vault.put(&p.account(), &stored)?;
        list.push(p.clone());
        if let Err(e) = self.persist(&list) {
            self.vault.remove(&p.account())?;
            return Err(e);
        }
        if let Some(old) = previous {
            if let Err(e) = self.vault.remove(&old.account()) {
                list.pop();
                list.push(old.clone());
                self.persist(&list)?;
                self.vault.remove(&p.account())?;
                return Err(e);
            }
        }
        Ok(p)
    }

    /// Forget a browser credential without orphaning drafts, changing the
    /// pinned identity or unregistering independent agent connections.
    pub fn forget_session(&self, previous: &Profile) -> Result<Profile, String> {
        let mut list = self.list()?;
        let index = list
            .iter()
            .position(|p| p == previous && p.browser && !p.signed_out)
            .ok_or("Browser session changed. Reload the workspace settings.")?;
        list[index].slot = Uuid::new_v4().to_string();
        list[index].signed_out = true;
        self.persist(&list)?;
        if let Err(error) = self.vault.remove(&previous.account()) {
            list[index] = previous.clone();
            self.persist(&list)?;
            return Err(error);
        }
        Ok(list.swap_remove(index))
    }
    fn agent_slot(p: &Profile, pair: &Pairing) -> String {
        format!("agent.{}.{}.{}", p.id, pair.agent, pair.digest)
    }
    pub fn agent_token(&self, id: &str, pair: &Pairing) -> Result<(Profile, String), String> {
        let profile = self.lookup(id)?;
        if !profile.agents.contains(pair) {
            return Err("Unknown agent".into());
        }
        let raw = self.vault.get(&Self::agent_slot(&profile, pair))?;
        let stored: Stored = serde_json::from_str(&raw).map_err(|_| "Re-pair this agent")?;
        if profile.endpoint != stored.endpoint || profile.actor_id != stored.actor_id {
            return Err("Pairing mismatch".into());
        }
        Ok((profile, stored.token))
    }
    pub fn pair(&self, previous: &Profile, pair: Pairing, token: String) -> Result<(), String> {
        let mut list = self.list()?;
        let p = list
            .iter_mut()
            .find(|p| *p == previous)
            .ok_or("Reload workspace settings")?;
        let key = Self::agent_slot(p, &pair);
        p.agents.push(pair);
        p.check()?;
        let raw = serde_json::to_string(&Stored {
            actor_id: p.actor_id.clone(),
            endpoint: p.endpoint.clone(),
            token,
        })
        .map_err(|_| "Cannot encode agent")?;
        self.vault.put(&key, &raw)?;
        if let Err(e) = self.persist(&list) {
            self.vault.remove(&key)?;
            return Err(e);
        }
        Ok(())
    }
    pub fn unpair(&self, id: &str, actor: &str) -> Result<String, String> {
        let mut list = self.list()?;
        let p = list
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or("Unknown workspace")?;
        let pos = p
            .agents
            .iter()
            .position(|v| v.agent == actor)
            .ok_or("Unknown agent")?;
        let pair = p.agents.remove(pos);
        let key = Self::agent_slot(p, &pair);
        self.persist(&list)?;
        if let Err(e) = self.vault.remove(&key) {
            list.iter_mut()
                .find(|p| p.id == id)
                .unwrap()
                .agents
                .push(pair);
            self.persist(&list)?;
            return Err(e);
        }
        Ok(pair.digest)
    }
    pub fn remove(&self, previous: &Profile) -> Result<(), String> {
        if !previous.agents.is_empty() {
            return Err("Disconnect paired agents before removing the workspace".into());
        }
        let mut list = self.list()?;
        if !list.contains(previous) {
            return Err("Workspace settings changed. Reload and try again.".into());
        }
        list.retain(|p| p.id != previous.id);
        self.persist(&list)?;
        if let Err(e) = self.vault.remove(&previous.account()) {
            list.push(previous.clone());
            self.persist(&list)?;
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, sync::Mutex};
    #[derive(Default)]
    struct Fake(Mutex<HashMap<String, String>>);
    impl Vault for Fake {
        fn get(&self, key: &str) -> Result<String, String> {
            self.0
                .lock()
                .unwrap()
                .get(key)
                .cloned()
                .ok_or("Missing entry".into())
        }
        fn put(&self, key: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(key.into(), value.into());
            Ok(())
        }
        fn remove(&self, key: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }
    #[test]
    fn browser_sessions_keep_identity_and_drafts_pinned_after_sign_out() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("workspaces.json");
        let profiles = Profiles::new(file.clone(), Fake::default());
        let user = "a".repeat(32);
        let secret = "b".repeat(64);
        let endpoint = "https://one.test";
        let first = profiles
            .save_session(None, "First", endpoint, &user, &secret)
            .unwrap();
        assert!(first.browser && !first.signed_out);
        assert!(!fs::read_to_string(&file).unwrap().contains(&secret));
        let out = profiles.forget_session(&first).unwrap();
        assert!(out.signed_out && out.browser);
        assert_ne!(first.slot, out.slot);
        assert!(profiles.credential(&first).is_err() && profiles.credential(&out).is_err());
        assert!(profiles.vault.0.lock().unwrap().is_empty());
        assert!(profiles
            .save_session(Some(&out), "First", endpoint, &"f".repeat(32), &secret)
            .is_err());
        assert!(profiles
            .save_session(Some(&out), "First", "https://other.test", &user, &secret)
            .is_err());
        let next = profiles
            .save_session(Some(&out), "First", endpoint, &user, &secret)
            .unwrap();
        assert_eq!(first.id, next.id);
        assert!(!next.signed_out);
        assert!(profiles.forget_session(&first).is_err());
        assert!(profiles.credential(&next).unwrap() == secret);
    }

    #[test]
    fn agent_slots_are_scoped_separate_and_removable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("workspaces.json");
        let profiles = Profiles::new(file.clone(), Fake::default());
        let p = profiles
            .save(
                None,
                "First",
                "https://one.test",
                &"a".repeat(32),
                &"b".repeat(64),
            )
            .unwrap();
        let pair = Pairing {
            agent: "c".repeat(32),
            digest: "d".repeat(64),
        };
        let token = "e".repeat(64);
        profiles.pair(&p, pair.clone(), token.clone()).unwrap();
        let updated = profiles.lookup(&p.id).unwrap();
        assert!(!fs::read_to_string(&file).unwrap().contains(&token));
        assert_eq!(profiles.agent_token(&p.id, &pair).unwrap().1, token);
        assert!(profiles.remove(&updated).is_err());
        assert!(profiles.pair(&updated, pair.clone(), token).is_err());
        assert_eq!(profiles.unpair(&p.id, &pair.agent).unwrap(), pair.digest);
        assert!(profiles.agent_token(&p.id, &pair).is_err());
        assert_eq!(profiles.credential(&p).unwrap(), "b".repeat(64));
    }
    #[test]
    fn credentials_never_follow_metadata_edits_or_other_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        let profiles = Profiles::new(path.clone(), Fake::default());
        let actor = "a".repeat(32);
        let token = "a0".repeat(32);
        let alt = "b1".repeat(32);
        let one = profiles
            .save(None, "First", "https://one.test", &actor, &token)
            .unwrap();
        let two = profiles
            .save(None, "Second", "https://two.test", &actor, &alt)
            .unwrap();
        let file = fs::read_to_string(&path).unwrap();
        assert!(!file.contains(&alt) && !file.contains(&token));
        fs::write(&path, file.replace("one.test", "other.test")).unwrap();
        assert!(profiles
            .credential(&profiles.lookup(&one.id).unwrap())
            .is_err());
        fs::write(&path, &file).unwrap();
        assert!(profiles
            .save(Some(&one), "New", &two.endpoint, &actor, &alt)
            .is_err());
        assert!(profiles
            .save(Some(&one), "New", &one.endpoint, &"c".repeat(32), &alt)
            .is_err());
        let updated = profiles
            .save(Some(&one), "New", &one.endpoint, &actor, &alt)
            .unwrap();
        assert_eq!(one.id, updated.id);
        assert!(profiles.credential(&one).is_err());
        assert!(profiles.remove(&one).is_err());
        assert_eq!(profiles.credential(&updated).unwrap(), alt);
        profiles.remove(&updated).unwrap();
        assert!(profiles.credential(&updated).is_err());
        assert_eq!(profiles.list().unwrap(), [two]);
        assert_eq!(profiles.vault.0.lock().unwrap().len(), 1);
    }
}
