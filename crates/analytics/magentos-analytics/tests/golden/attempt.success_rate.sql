SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.ended_at, 'UTC') AS bucket, fact.repository_id::text AS d0, (count(*) FILTER (WHERE fact.outcome::text = $4)::float8 / NULLIF(count(*), 0))::float8 AS value FROM attempts fact WHERE fact.ended_at >= $1 AND fact.ended_at < $2 AND fact.project_id = $3 GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $5
