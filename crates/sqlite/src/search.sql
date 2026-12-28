-- Scope the exact-ID shortcut as well as the final matches. A ticket outside
-- this set must never suppress an authorized full-text match.
WITH visible AS NOT MATERIALIZED (
  SELECT rowid AS rowid,* FROM tickets
  WHERE (:scope IS NULL OR project IN (SELECT value FROM json_each(:scope)))
    AND (:project IS NULL OR project=:project)
), exact AS MATERIALIZED (
  SELECT 1 WHERE :id='' OR EXISTS(SELECT 1 FROM visible WHERE id=:id)
), contributors AS NOT MATERIALIZED (
  SELECT ticket, actor_id FROM activity
  UNION ALL
  SELECT ticket, json_extract(actor,'$.id') FROM notes
), words AS MATERIALIZED (
  SELECT rowid AS rid,
    CASE WHEN NOT :summary THEN snippet(ft,-1,'','','…',22) END AS excerpt,
    CASE WHEN NOT :summary THEN bm25(ft,6,2,3,1) END AS score
  FROM ft WHERE ft MATCH :words AND NOT EXISTS(SELECT 1 FROM exact)
), matches AS (
  SELECT rid,excerpt,score,0 AS tier FROM words
  UNION ALL
  SELECT rowid,
    CASE WHEN NOT :summary THEN snippet(fragments,-1,'','','…',64) END,
    CASE WHEN NOT :summary THEN bm25(fragments,6,2,3,1) END,1
  FROM fragments
  WHERE fragments MATCH :parts AND NOT EXISTS(SELECT 1 FROM exact)
    AND rowid NOT IN (SELECT rid FROM words)
    AND (:required IS NULL OR rowid IN (SELECT rowid FROM ft WHERE ft MATCH :required))
  UNION ALL
  SELECT rowid,CASE WHEN NOT :summary THEN substr(description,1,160) END,0,0
  FROM visible WHERE :id='' OR id=:id
), filtered AS (
SELECT t.id,t.title,t.status,t.project,t.priority,t.updated,t.revision,t.created,
       t.target_version,t.assignee_id,t.created_by,rid,excerpt,score,tier
FROM matches JOIN visible t ON t.rowid=rid
WHERE (:status IS NULL OR status=:status)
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
)
{select}
