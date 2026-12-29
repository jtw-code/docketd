-- Keep the ordered layout only. A saved-view ID can outlive access to the
-- referenced search. Never copy resolved searches or ticket results here.
CREATE TABLE dashboards (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32 AND id NOT GLOB '*[^a-f0-9]*'),
    owner TEXT NOT NULL REFERENCES identities(id),
    name TEXT NOT NULL COLLATE NOCASE,
    revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision > 0),
    columns INTEGER NOT NULL CHECK(columns IN (1,2)),
    widgets TEXT NOT NULL CHECK(json_type(widgets)='array' AND json_array_length(widgets) BETWEEN 1 AND 24),
    UNIQUE(owner,name)
);
CREATE TABLE dashboard_shares (
    dashboard_id TEXT NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    viewer TEXT NOT NULL REFERENCES identities(id),
    PRIMARY KEY (dashboard_id, viewer)
) WITHOUT ROWID;
CREATE INDEX dashboards_by_viewer ON dashboard_shares(viewer, dashboard_id);
