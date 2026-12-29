-- Installation-local only. Names and email addresses never identify bindings.
CREATE TABLE oidc_policy (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    issuer TEXT NOT NULL,
    enforced INTEGER NOT NULL CHECK(enforced IN (0,1))
);
CREATE TABLE oidc_bindings (
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    user_id TEXT UNIQUE REFERENCES identities(id),
    issued_at INTEGER NOT NULL,
    lease_until INTEGER NOT NULL,
    mapped_role TEXT CHECK(mapped_role IN ('admin','member','viewer')),
    PRIMARY KEY(issuer,subject),
    CHECK(mapped_role IS NULL OR user_id IS NOT NULL)
) WITHOUT ROWID;
ALTER TABLE auth_credentials ADD COLUMN oidc INTEGER NOT NULL DEFAULT 0
    CHECK(oidc IN (0,1) AND (oidc=0 OR (parent_id IS NULL AND expires_at IS NOT NULL)));

-- Never count a browser session toward the last-admin safeguard. While
-- enforced, the retained local recovery credential must not expire.
DROP VIEW auth_admins;
CREATE VIEW auth_admins AS
SELECT g.user_id
FROM auth_grants g JOIN identities i ON i.id=g.user_id
JOIN auth_credentials c ON c.principal_id=g.user_id
WHERE i.active AND i.owner_id IS NULL AND g.role='admin' AND g.projects IS NULL
  AND c.projects IS NULL AND c.writable AND c.revoked_at IS NULL
  AND c.parent_id IS NULL AND c.oidc=0
  AND NOT EXISTS(SELECT 1 FROM oidc_bindings b WHERE b.user_id=g.user_id)
  AND (c.expires_at IS NULL OR
      (c.expires_at > unixepoch() AND NOT EXISTS(SELECT 1 FROM oidc_policy WHERE enforced)));

CREATE TRIGGER disable_oidc_lease AFTER UPDATE OF active ON identities
WHEN old.active AND NOT new.active
BEGIN
    UPDATE oidc_bindings SET lease_until=0 WHERE user_id=old.id;
END;
