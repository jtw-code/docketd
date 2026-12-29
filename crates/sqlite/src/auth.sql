-- Installation-local permissions and credentials. Never export these tables.
CREATE TABLE auth_grants (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES identities(id),
    role TEXT NOT NULL CHECK(role IN ('admin','member','viewer')),
    projects TEXT CHECK(projects IS NULL OR json_type(projects)='array'),
    create_projects INTEGER NOT NULL CHECK(create_projects IN (0,1))
);
CREATE TABLE auth_credentials (
    id TEXT PRIMARY KEY NOT NULL,
    principal_id TEXT NOT NULL REFERENCES identities(id),
    name TEXT NOT NULL,
    digest BLOB UNIQUE,
    projects TEXT CHECK(projects IS NULL OR json_type(projects)='array'),
    writable INTEGER NOT NULL CHECK(writable IN (0,1)),
    issued_at INTEGER NOT NULL DEFAULT (unixepoch()),
    expires_at INTEGER,
    last_used_at INTEGER,
    revoked_at INTEGER,
    parent_id TEXT REFERENCES auth_credentials(id),
    CHECK(parent_id IS NULL OR expires_at IS NOT NULL),
    CHECK((revoked_at IS NULL AND typeof(digest)='blob' AND length(digest)=32)
          OR (revoked_at IS NOT NULL AND digest IS NULL))
);
CREATE INDEX credentials_by_principal ON auth_credentials(principal_id);
CREATE INDEX sessions_by_parent ON auth_credentials(parent_id) WHERE parent_id IS NOT NULL;

-- A session or a scoped credential cannot be the sole path to administration.
CREATE VIEW auth_admins AS
SELECT g.user_id
FROM auth_grants g JOIN identities i ON i.id=g.user_id
JOIN auth_credentials c ON c.principal_id=g.user_id
WHERE i.active AND i.owner_id IS NULL AND g.role='admin' AND g.projects IS NULL
  AND c.projects IS NULL AND c.writable AND c.revoked_at IS NULL
  AND c.parent_id IS NULL AND (c.expires_at IS NULL OR c.expires_at > unixepoch());

CREATE TRIGGER disable_identity BEFORE UPDATE OF active ON identities
WHEN old.active AND NOT new.active AND EXISTS(SELECT 1 FROM auth_admins WHERE user_id=old.id)
  AND NOT EXISTS(SELECT 1 FROM auth_admins WHERE user_id<>old.id)
BEGIN
    SELECT RAISE(ABORT,'Cannot disable the last active administrator');
END;
-- Re-enabling a person never resurrects their old secrets or their agents' sessions.
CREATE TRIGGER revoke_on_disable AFTER UPDATE OF active ON identities
WHEN old.active AND NOT new.active
BEGIN
    UPDATE auth_credentials SET revoked_at=unixepoch(),digest=NULL
      WHERE revoked_at IS NULL AND (principal_id=old.id OR
            principal_id IN (SELECT id FROM identities WHERE owner_id=old.id));
END;
