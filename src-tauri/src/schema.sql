PRAGMA foreign_keys=ON;
PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS projects(prefix TEXT PRIMARY KEY,name TEXT NOT NULL, seq INTEGER NOT NULL DEFAULT 0);
INSERT OR IGNORE INTO projects(prefix,name) VALUES('DKT','Docket');
CREATE TABLE IF NOT EXISTS tickets(
 id TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(prefix),
 title TEXT NOT NULL, description TEXT NOT NULL, status TEXT NOT NULL,
 priority TEXT NOT NULL, labels TEXT NOT NULL CHECK(json_valid(labels)),
 created TEXT NOT NULL, updated TEXT NOT NULL, revision INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS recent ON tickets(updated DESC);
CREATE INDEX IF NOT EXISTS by_status ON tickets(status,updated DESC);
CREATE TABLE IF NOT EXISTS notes(
 seq INTEGER PRIMARY KEY, ticket TEXT NOT NULL REFERENCES tickets(id),
 author TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL,
 urls TEXT NOT NULL CHECK(json_valid(urls)), created TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS history ON notes(ticket,seq);
CREATE TABLE IF NOT EXISTS requests(key TEXT PRIMARY KEY,payload TEXT NOT NULL,result TEXT NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS ft USING fts5(title,description,labels,notes);
CREATE TRIGGER IF NOT EXISTS ticket_insert AFTER INSERT ON tickets BEGIN
 INSERT INTO ft(rowid,title,description,labels,notes) VALUES(new.rowid,new.title,new.description,new.labels,'');
END;
CREATE TRIGGER IF NOT EXISTS ticket_update AFTER UPDATE OF title,description,labels ON tickets BEGIN
 UPDATE ft SET title=new.title,description=new.description,labels=new.labels WHERE rowid=new.rowid;
END;
CREATE TRIGGER IF NOT EXISTS note_insert AFTER INSERT ON notes BEGIN
 UPDATE ft SET notes=notes||char(10)||new.body WHERE rowid=(SELECT rowid FROM tickets WHERE id=new.ticket);
END;
