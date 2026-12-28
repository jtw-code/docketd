WITH contributors AS NOT MATERIALIZED (
  SELECT ticket, actor_id FROM activity
  UNION ALL
  SELECT ticket, json_extract(actor,'$.id') FROM notes
), words AS MATERIALIZED (
  SELECT rowid AS rid,snippet(ft,-1,'','','…',22) AS excerpt,bm25(ft,6,2,3,1) AS score
  FROM ft WHERE ft MATCH :words AND :exact IS NULL
), matches AS (
  SELECT rid,excerpt,score,0 AS tier FROM words
  UNION ALL
  SELECT rowid,snippet(fragments,-1,'','','…',64),bm25(fragments,6,2,3,1),1
  FROM fragments
  WHERE fragments MATCH :parts AND :exact IS NULL
    AND rowid NOT IN (SELECT rid FROM words)
    AND (:required IS NULL OR rowid IN (SELECT rowid FROM ft WHERE ft MATCH :required))
  UNION ALL
  SELECT rowid,substr(description,1,160),0,0 FROM tickets WHERE :exact='' OR id=:exact
)
SELECT id,title,status,project,substr(excerpt,1,280),priority,updated,revision,created,target_version,assignee_id
FROM matches JOIN tickets t ON t.rowid=rid
WHERE (:project IS NULL OR project=:project)
  AND (:status IS NULL OR status=:status)
  AND (:assignee IS NULL OR coalesce(t.assignee_id,'')=:assignee)
  AND (:creator IS NULL OR json_extract(t.created_by,'$.id')=:creator)
  AND (:contributor IS NULL OR EXISTS(SELECT 1 FROM contributors c WHERE c.ticket=t.id AND c.actor_id=:contributor))
  AND (:target IS NULL OR coalesce(target_version,'')=:target)
  AND (:priority IS NULL OR priority=:priority)
  AND (NOT :open OR status!='Done')
  AND (:label IS NULL OR EXISTS(SELECT 1 FROM json_each(labels) WHERE value=:label COLLATE NOCASE))
  AND (:since IS NULL OR updated>=:since)
  AND (:until IS NULL OR substr(updated,1,10)<=:until)
  AND (NOT :commit OR EXISTS(SELECT 1 FROM notes n WHERE n.ticket=t.id AND n.commit_ref IS NOT NULL))
  AND ((:kind IS NULL AND :author IS NULL AND :links=0)
       OR EXISTS(SELECT 1 FROM notes n WHERE n.ticket=t.id
         AND (:author IS NULL OR n.author=:author)
         AND (:kind IS NULL OR n.kind=:kind)
         AND (NOT :links OR json_array_length(n.urls)>0)
         ))
  AND ({dql})
ORDER BY {order},updated DESC,rid DESC LIMIT :limit OFFSET :offset
