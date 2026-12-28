WITH matches AS (
 SELECT rowid AS rid,snippet(ft,-1,'','','…',22) AS excerpt,bm25(ft,6,2,3,1) AS score
 FROM ft WHERE ft MATCH ?1 AND ?2 IS NULL
 UNION ALL
 SELECT rowid,substr(description,1,160),0 FROM tickets WHERE ?2='' OR id=?2
)
SELECT id,title,status,project,substr(excerpt,1,280),priority,updated,revision
FROM matches JOIN tickets t ON t.rowid=rid
WHERE (?3 IS NULL OR project=?3) AND (?4 IS NULL OR status=?4)
AND (?5 IS NULL OR EXISTS(SELECT 1 FROM json_each(labels) WHERE value=?5 COLLATE NOCASE))
ORDER BY score, updated DESC, rid DESC LIMIT ?6 OFFSET ?7
