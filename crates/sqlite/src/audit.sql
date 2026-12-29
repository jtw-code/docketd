-- Installation-local. There are no cascading references to mutable principals.
CREATE TABLE audit_policy (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    days INTEGER NOT NULL CHECK(days BETWEEN 1 AND 3650),
    next_cleanup INTEGER NOT NULL
);
INSERT INTO audit_policy VALUES (1,90,0);
CREATE TABLE audit_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp INTEGER NOT NULL DEFAULT (unixepoch()),
    request_id TEXT NOT NULL CHECK(length(request_id)=32),
    actor_id TEXT,
    owner_id TEXT,
    credential_id TEXT,
    action TEXT NOT NULL,
    resource TEXT,
    outcome TEXT NOT NULL CHECK(outcome IN ('ok','denied','error','conflict','replayed','unchanged'))
);
CREATE INDEX audit_time ON audit_events(timestamp);
CREATE INDEX audit_action ON audit_events(action,id);
CREATE INDEX audit_actor ON audit_events(actor_id,id);
CREATE INDEX audit_owner ON audit_events(owner_id,id);
CREATE INDEX audit_resource ON audit_events(resource,id);
