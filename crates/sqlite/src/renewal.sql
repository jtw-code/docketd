ALTER TABLE oidc_policy ADD COLUMN profile TEXT;
ALTER TABLE oidc_policy ADD COLUMN freshness INTEGER NOT NULL DEFAULT 0;
ALTER TABLE oidc_bindings ADD COLUMN directory_until INTEGER NOT NULL DEFAULT 0;
CREATE TABLE oidc_devices (
    credential TEXT PRIMARY KEY REFERENCES auth_credentials(id),
    sealed BLOB NOT NULL,
    deadline INTEGER NOT NULL,
    renew_at INTEGER NOT NULL
);
CREATE TRIGGER forget_device AFTER UPDATE OF revoked_at ON auth_credentials
WHEN new.oidc AND new.revoked_at IS NOT NULL
BEGIN
    DELETE FROM oidc_devices WHERE credential=new.id;
END;
