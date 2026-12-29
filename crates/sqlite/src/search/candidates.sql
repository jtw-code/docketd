-- The FTS indexes provide an upper bound on matching tickets. SQL UNION
-- resolves duplicates across notes before we touch any text. Read metadata
-- and filtered note history only for these candidates.
-- Filter the candidates before materializing any note history or applying
-- the per-candidate memory limit, including when called from DQL.
WITH visible AS NOT MATERIALIZED (
  SELECT rowid AS rid,id FROM tickets
  WHERE (?4 IS NULL OR project IN (SELECT value FROM json_each(?4)))
    AND (?5 IS NULL OR project=?5)
), words(rid) AS MATERIALIZED (
  SELECT rid FROM visible WHERE rid IN (SELECT rowid FROM ft WHERE ft MATCH ?1)
  UNION SELECT t.rid FROM visible t JOIN notes n ON n.ticket=t.id
        WHERE n.seq IN (SELECT rowid FROM note_words WHERE note_words MATCH ?1)
), parts(rid) AS MATERIALIZED (
  SELECT rid FROM visible WHERE rid IN (SELECT rowid FROM fragments WHERE fragments MATCH ?2)
  UNION SELECT t.rid FROM visible t JOIN notes n ON n.ticket=t.id
        WHERE n.seq IN (SELECT rowid FROM note_fragments WHERE note_fragments MATCH ?2)
), candidates AS (
  SELECT rid FROM words UNION SELECT rid FROM parts
)
SELECT d.rid,d.title,d.description,d.labels,
  CASE WHEN l.note_chars<=?3 THEN
    coalesce((SELECT group_concat(char(10)||body,'' ORDER BY seq)
              FROM searchable_notes WHERE ticket=d.id),'')
  END,d.id,d.rid IN words,d.rid IN parts
FROM candidates c JOIN documents d ON d.rid=c.rid JOIN search_lengths l ON l.id=d.id
