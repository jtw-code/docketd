-- An absent row is private, including for every pre-existing view.
CREATE TABLE view_shares (
    view_id TEXT NOT NULL REFERENCES saved_views(id) ON DELETE CASCADE,
    viewer TEXT NOT NULL REFERENCES identities(id),
    PRIMARY KEY (view_id, viewer)
) WITHOUT ROWID;
CREATE INDEX shared_views_by_viewer ON view_shares(viewer, view_id);
