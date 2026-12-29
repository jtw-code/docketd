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
pub struct Profile {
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
    pub fn remove(&self, previous: &Profile) -> Result<(), String> {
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
