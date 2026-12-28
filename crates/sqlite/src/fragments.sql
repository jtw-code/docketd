-- Share one copy of the searchable text between word and substring indexes.
CREATE TABLE documents(
  rid INTEGER PRIMARY KEY, title TEXT, description TEXT, labels TEXT, notes TEXT, id TEXT
);
-- Rebuild from authoritative rows even if the legacy index is incomplete.
-- Match note_insert's leading newline and chronological sequence.
INSERT INTO documents
  SELECT t.rowid, t.title, t.description, t.labels,
         coalesce((SELECT group_concat(char(10) || n.body, '' ORDER BY n.seq)
                   FROM notes n WHERE n.ticket = t.id), ''), t.id
  FROM tickets t;
DROP TRIGGER ticket_insert;
DROP TRIGGER ticket_update;
DROP TRIGGER note_insert;
DROP TABLE ft;
CREATE VIRTUAL TABLE ft USING fts5(
  title,description,labels,notes,id,content='documents',content_rowid='rid'
);
CREATE VIRTUAL TABLE fragments USING fts5(
  title,description,labels,notes,id,content='documents',content_rowid='rid',tokenize='trigram'
);
INSERT INTO ft(ft) VALUES('rebuild');
INSERT INTO fragments(fragments) VALUES('rebuild');

CREATE TRIGGER index_document AFTER INSERT ON documents BEGIN
  INSERT INTO ft(rowid,title,description,labels,notes,id)
    VALUES(new.rid,new.title,new.description,new.labels,new.notes,new.id);
  INSERT INTO fragments(rowid,title,description,labels,notes,id)
    VALUES(new.rid,new.title,new.description,new.labels,new.notes,new.id);
END;

-- FTS5 external-content deletes need the original text for every column.
CREATE TRIGGER reindex_document AFTER UPDATE ON documents BEGIN
  INSERT INTO ft(ft,rowid,title,description,labels,notes,id)
    VALUES('delete',old.rid,old.title,old.description,old.labels,old.notes,old.id);
  INSERT INTO fragments(fragments,rowid,title,description,labels,notes,id)
    VALUES('delete',old.rid,old.title,old.description,old.labels,old.notes,old.id);
  INSERT INTO ft(rowid,title,description,labels,notes,id)
    VALUES(new.rid,new.title,new.description,new.labels,new.notes,new.id);
  INSERT INTO fragments(rowid,title,description,labels,notes,id)
    VALUES(new.rid,new.title,new.description,new.labels,new.notes,new.id);
END;

CREATE TRIGGER ticket_insert AFTER INSERT ON tickets BEGIN
  INSERT INTO documents VALUES(new.rowid,new.title,new.description,new.labels,'',new.id);
END;
CREATE TRIGGER ticket_update AFTER UPDATE OF title,description,labels ON tickets
WHEN new.title != old.title OR new.description != old.description OR new.labels != old.labels
BEGIN
  UPDATE documents SET title=new.title,description=new.description,labels=new.labels WHERE rid=new.rowid;
END;
CREATE TRIGGER note_insert AFTER INSERT ON notes BEGIN
  UPDATE documents SET notes=notes||char(10)||new.body WHERE rid=(SELECT rowid FROM tickets WHERE id=new.ticket);
END;
