-- The aggregate ticket index cannot tell whether the same individual note
-- matches both a text term and an author, kind, URL or date predicate.
CREATE VIRTUAL TABLE note_words USING fts5(
  body, content='notes', content_rowid='seq'
);
CREATE VIRTUAL TABLE note_fragments USING fts5(
  body, content='notes', content_rowid='seq', tokenize='trigram'
);
INSERT INTO note_words(note_words) VALUES('rebuild');
INSERT INTO note_fragments(note_fragments) VALUES('rebuild');

-- Activity notes are append-only.
CREATE TRIGGER index_note AFTER INSERT ON notes BEGIN
  INSERT INTO note_words(rowid, body) VALUES(new.seq, new.body);
  INSERT INTO note_fragments(rowid, body) VALUES(new.seq, new.body);
END;
