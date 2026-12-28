SELECT {key} AS bucket, count(*)
FROM filtered
GROUP BY bucket
ORDER BY bucket
