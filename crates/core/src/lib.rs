pub mod model;
use anyhow::{ensure, Result};
use model::*;
use semver::Version;

#[derive(Debug)]
pub struct Conflict(pub i64);
impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Revision conflict. Current revision is {}", self.0)
    }
}
impl std::error::Error for Conflict {}

pub fn required(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.contains('\0')
}
pub fn project(p: &Project) -> Result<()> {
    ensure!(
        required(&p.name, 100)
            && required(&p.prefix, 12)
            && p.prefix.bytes().all(|c| c.is_ascii_uppercase()),
        "Use a project name and 1–12 uppercase letters for the prefix"
    );
    Ok(())
}
pub fn status(s: &str) -> Result<()> {
    ensure!(
        matches!(
            s,
            "Backlog" | "In progress" | "Blocked" | "In review" | "Done"
        ),
        "Unknown status"
    );
    Ok(())
}
pub fn target_version(value: &str) -> Result<String> {
    let value = value.trim();
    let version = value.strip_prefix('v').unwrap_or(value);
    ensure!(
        version.len() <= 64 && Version::parse(version).is_ok(),
        "Expected a target version like 1.2.0 or 1.2.0-rc.1 (64 characters max)"
    );
    Ok(version.to_owned())
}

pub fn validate(t: &Ticket) -> Result<()> {
    ensure!(
        required(&t.title, 300) && t.description.len() <= 100000,
        "Title required (300 bytes max), description up to 100 KB"
    );
    ensure!(
        t.revision > 0 && t.labels.len() <= 32 && t.labels.iter().all(|l| required(l, 60)),
        "Invalid revision or labels"
    );
    if let Some(v) = &t.target_version {
        ensure!(target_version(v)? == *v, "Noncanonical target version");
    }
    if let Some(value) = &t.pull_request_url {
        let url = url::Url::parse(value).ok();
        ensure!(
            value.len() <= 4096
                && value.starts_with("https://")
                && !value.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\')
                && url.is_some_and(|u| u.scheme() == "https"
                    && u.has_host()
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.path() != "/"
                    && u.query().is_none()
                    && u.fragment().is_none()),
            "Use a direct HTTPS pull request URL without credentials, query or fragment"
        );
    }
    if let Some(branch) = &t.target_branch {
        ensure!(
            t.pull_request_url.is_some()
                && required(branch, 255)
                && !branch.contains(|c: char| c.is_control() || c.is_whitespace()),
            "Provide a pull request URL and a target branch of up to 255 bytes without spaces"
        );
    }
    priority(&t.priority)?;
    status(&t.status)
}
pub fn priority(value: &str) -> Result<()> {
    ensure!(
        matches!(value, "Low" | "Normal" | "High" | "Urgent"),
        "Unknown priority"
    );
    Ok(())
}
pub fn evidence(s: &str) -> Result<()> {
    let url = url::Url::parse(s)?;
    ensure!(
        matches!(url.scheme(), "https" | "http") && url.host().is_some() && s.len() <= 4096,
        "Expected an HTTP(S) evidence URL"
    );
    Ok(())
}

pub fn validate_note(n: &Note) -> Result<()> {
    ensure!(
        required(&n.text, 50000) && n.urls.len() <= 12,
        "Note required (50 KB max), up to 12 links"
    );
    if let Some(c) = &n.commit {
        ensure!(
            n.kind == "status"
                && n.text.ends_with("→ Done")
                && required(&c.repository, 512)
                && (7..=64).contains(&c.hash.len())
                && c.hash.bytes().all(|v| v.is_ascii_hexdigit())
                && c.branch.as_ref().is_none_or(|b| required(b, 255)),
            "Provide repository, 7–64 hexadecimal commit hash and optional branch when closing"
        );
    }
    for u in &n.urls {
        evidence(u)?;
    }
    Ok(())
}

/// Set by the transport. A request body cannot choose its caller.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Caller {
    Human,
    Agent,
}
impl Caller {
    // In an unauthenticated instance, both transports belong to Default User.
    pub const DEFAULT_OWNER: &'static str = "default";
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
        }
    }
}
impl From<Caller> for Actor {
    fn from(origin: Caller) -> Self {
        Self {
            id: Caller::DEFAULT_OWNER.into(),
            owner_id: Caller::DEFAULT_OWNER.into(),
            origin,
        }
    }
}
impl Actor {
    pub fn check(&self, identity: &Identity) -> Result<()> {
        ensure!(
            identity.id == self.id
                && self.owner_id == identity.owner_id.as_deref().unwrap_or(&identity.id),
            "Caller owner does not match registered identity"
        );
        ensure!(
            self.id == Caller::DEFAULT_OWNER
                || (self.origin == Caller::Agent) == identity.owner_id.is_some(),
            "Caller origin does not match registered identity"
        );
        Ok(())
    }
}
impl Operation {
    pub fn authorize(&self, caller: Caller) -> Result<()> {
        ensure!(
            !matches!(self, Self::SaveIdentity(_)) || caller == Caller::Human,
            "Only a human can manage people and agents"
        );
        ensure!(
            !matches!(self, Self::Review(_)) || caller == Caller::Human,
            "Only a human can approve a ticket in review"
        );
        Ok(())
    }
    pub fn request_key(&self, caller: &Actor) -> Result<Option<String>> {
        let id = match self {
            Self::CreateTicket(a) => a.request_id.as_ref(),
            Self::AddNote(a) => a.request_id.as_ref(),
            _ => None,
        };
        id.map(|id| {
            ensure!(required(id, 128), "Invalid request ID");
            // Retain existing single-user keys exactly. Named principals have
            // a separate namespace, outside both legacy role prefixes.
            if caller.id == Caller::DEFAULT_OWNER {
                Ok(format!("{}:{id}", caller.origin.as_str()))
            } else {
                Ok(format!("principal:{}:{id}", caller.id))
            }
        })
        .transpose()
    }
}
