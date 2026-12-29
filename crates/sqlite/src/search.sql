-- Scope the exact-ID shortcut as well as the final matches. A ticket outside
-- this set must never suppress an authorized full-text match.
WITH visible AS NOT MATERIALIZED (
  SELECT rowid AS rowid,* FROM tickets
  WHERE (:scope IS NULL OR project IN (SELECT value FROM json_each(:scope)))
    AND (:project IS NULL OR project=:project)
), contributors AS NOT MATERIALIZED (
  SELECT ticket, actor_id FROM activity
  UNION ALL
  SELECT ticket, json_extract(actor,'$.id') FROM notes
), matches AS (
  SELECT value->>0 AS rid, value->>1 AS excerpt, value->>2 AS score, value->>3 AS tier
  FROM json_each(:matches)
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
