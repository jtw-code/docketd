-- These records never appear in the portable ticket archive.
CREATE TABLE oauth_clients (
    client TEXT PRIMARY KEY,
    issuer TEXT NOT NULL,
    registration TEXT NOT NULL
);
CREATE TABLE oauth_flow (
    request TEXT PRIMARY KEY,
    client TEXT NOT NULL REFERENCES oauth_clients(client),
    state TEXT NOT NULL,
    challenge TEXT NOT NULL,
    cookie BLOB UNIQUE,
    deadline INTEGER NOT NULL,
    grant_id TEXT UNIQUE REFERENCES auth_credentials(id),
    code BLOB UNIQUE
);
CREATE TABLE oauth_refresh (
    digest BLOB PRIMARY KEY,
    grant_id TEXT NOT NULL REFERENCES auth_credentials(id),
    spent INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX refresh_by_grant ON oauth_refresh(grant_id);
