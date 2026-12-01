SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.bucket, 'UTC') AS bucket, fact.repository_id::text AS d0, (avg(fact.waiting))::float8 AS value FROM (SELECT fact.bucket AS bucket, fact.repository_id AS repository_id, sum(fact.waiting) AS waiting FROM rollup_queue_hour fact WHERE fact.bucket >= $1 AND fact.bucket < $2 AND fact.project_id = $3 GROUP BY 1, 2) fact GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $4
