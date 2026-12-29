-- Installation-local policy and grants. No secrets in portable exports.
CREATE TABLE access_policy (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    policy TEXT NOT NULL
);
INSERT INTO access_policy VALUES (1,'{"self_service":false,"human_days":90,"agent_days":90,"max_human_days":365,"max_agent_days":365,"access_seconds":300,"idle_days":90}');
CREATE TABLE delegations (
    grant_id TEXT PRIMARY KEY REFERENCES auth_credentials(id),
    authority_id TEXT REFERENCES auth_credentials(id),
    client TEXT
);
CREATE INDEX delegated_by ON delegations(authority_id);

-- A personal credential cannot be used to create independent authority.
-- Interactive browser consent is independent of device logout.
CREATE TRIGGER revoke_delegations AFTER UPDATE OF revoked_at ON auth_credentials
WHEN new.revoked_at IS NOT NULL AND old.revoked_at IS NULL
BEGIN
    UPDATE auth_credentials SET revoked_at=new.revoked_at,digest=NULL
    WHERE revoked_at IS NULL AND coalesce(parent_id,id) IN
        (SELECT grant_id FROM delegations WHERE authority_id=new.id);
END;
