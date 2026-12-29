-- Generated link history names another ticket, potentially outside the
-- reader's scope. Keep its body in notes but out of every text index.
DROP TRIGGER note_insert;
DROP TRIGGER index_note;
DROP TABLE note_words;
DROP TABLE note_fragments;

CREATE VIEW searchable_notes AS
  SELECT seq,ticket,body FROM notes WHERE kind <> 'link';

-- The reindex_document trigger replaces both aggregate FTS entries, including
-- the text used to produce snippets. Include links that have since been removed.
UPDATE documents
SET notes=coalesce((SELECT group_concat(char(10) || n.body, '' ORDER BY n.seq)
                    FROM searchable_notes n WHERE n.ticket=documents.id), '')
WHERE id IN (SELECT ticket FROM notes WHERE kind='link');

-- Use the filtered view as external content so even a later FTS rebuild
-- cannot silently add the link bodies back.
CREATE VIRTUAL TABLE note_words USING fts5(
  body, content='searchable_notes', content_rowid='seq'
);
CREATE VIRTUAL TABLE note_fragments USING fts5(
  body, content='searchable_notes', content_rowid='seq', tokenize='trigram'
);
INSERT INTO note_words(note_words) VALUES('rebuild');
INSERT INTO note_fragments(note_fragments) VALUES('rebuild');

CREATE TRIGGER note_insert AFTER INSERT ON notes WHEN new.kind <> 'link' BEGIN
  UPDATE documents SET notes=notes||char(10)||new.body WHERE rid=(SELECT rowid FROM tickets WHERE id=new.ticket);
  INSERT INTO note_words(rowid,body) VALUES(new.seq,new.body);
  INSERT INTO note_fragments(rowid,body) VALUES(new.seq,new.body);
END;
