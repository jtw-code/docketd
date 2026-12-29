-- The ticket FTS tables now hold only ticket fields. Non-link notes are
-- already indexed individually in note_words and note_fragments (v10).
-- Leave the old empty column in place so external-content rebuilds, deletes
-- and edits keep exactly the original shape and column numbers.
DROP TRIGGER note_insert;
UPDATE documents SET notes='' WHERE notes<>'';

-- BM25's corpus average needs the length of every *logical* ticket, even
-- tickets that didn't match. Store additive lengths, never a copy of history.
-- Each searchable note starts with one newline. That separates words and
-- contributes one character to the continuous stream of trigrams.
CREATE TABLE search_lengths(
  id TEXT PRIMARY KEY, words INTEGER NOT NULL, grams INTEGER NOT NULL,
  note_words INTEGER NOT NULL DEFAULT 0, note_chars INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE VIEW field_lengths AS
  SELECT id, docket_words(title||' '||description||' '||labels||' '||id) AS words,
    max(0,length(title)-2)+max(0,length(description)-2)+max(0,length(labels)-2)+max(0,length(id)-2) AS grams
  FROM tickets;
INSERT INTO search_lengths(id,words,grams,note_words,note_chars)
  SELECT id,words,grams,coalesce(w,0),coalesce(c,0) FROM field_lengths
  LEFT JOIN (SELECT ticket,sum(docket_words(body)) w,sum(1+length(body)) c
             FROM searchable_notes GROUP BY ticket) ON ticket=id;

CREATE TRIGGER length_insert AFTER INSERT ON tickets BEGIN
  INSERT INTO search_lengths(id,words,grams) SELECT * FROM field_lengths WHERE id=new.id;
END;
CREATE TRIGGER length_update AFTER UPDATE OF title,description,labels ON tickets
WHEN new.title != old.title OR new.description != old.description OR new.labels != old.labels
BEGIN
  UPDATE search_lengths SET (words,grams)=(SELECT words,grams FROM field_lengths WHERE id=new.id)
  WHERE id=new.id;
END;
CREATE TRIGGER note_insert AFTER INSERT ON notes WHEN new.kind <> 'link' BEGIN
  INSERT INTO note_words(rowid,body) VALUES(new.seq,new.body);
  INSERT INTO note_fragments(rowid,body) VALUES(new.seq,new.body);
  UPDATE search_lengths SET note_words=note_words+docket_words(new.body),
                            note_chars=note_chars+1+length(new.body) WHERE id=new.ticket;
END;
