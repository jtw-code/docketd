-- Existing authors are origin labels only. Leave their unknown identities
-- null rather than assigning historical work to a newly registered human.
ALTER TABLE tickets ADD COLUMN created_by TEXT CHECK(json_valid(created_by) OR created_by IS NULL);
ALTER TABLE tickets ADD COLUMN updated_by TEXT CHECK(json_valid(updated_by) OR updated_by IS NULL);
ALTER TABLE tickets ADD COLUMN reviewed_by TEXT CHECK(json_valid(reviewed_by) OR reviewed_by IS NULL);
ALTER TABLE tickets ADD COLUMN closed_by TEXT CHECK(json_valid(closed_by) OR closed_by IS NULL);
ALTER TABLE tickets ADD COLUMN assignee_id TEXT REFERENCES identities(id);
ALTER TABLE notes ADD COLUMN actor TEXT CHECK(json_valid(actor) OR actor IS NULL);
ALTER TABLE notes ADD COLUMN previous_assignee_id TEXT REFERENCES identities(id);
ALTER TABLE notes ADD COLUMN assignee_id TEXT REFERENCES identities(id);
CREATE INDEX assigned ON tickets(assignee_id);
CREATE INDEX creator ON tickets(json_extract(created_by,'$.id'));
CREATE TABLE activity (
  ticket TEXT NOT NULL REFERENCES tickets(id),
  revision INTEGER NOT NULL CHECK(revision>0),
  created TEXT NOT NULL,
  actor_id TEXT NOT NULL REFERENCES identities(id),
  owner_id TEXT NOT NULL REFERENCES identities(id),
  origin TEXT NOT NULL CHECK(origin IN ('human','agent')),
  action TEXT NOT NULL CHECK(action IN ('create','update','note','assign','review','link','unlink')),
  PRIMARY KEY(ticket,revision)
);
CREATE INDEX contributor ON activity(actor_id,ticket);
