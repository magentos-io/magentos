SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.reported_at, 'UTC') AS bucket, fact.repository_id::text AS d0, (count(*) FILTER (WHERE fact.outcome::text = $5)::float8 / NULLIF(count(*), 0))::float8 AS value FROM verifications fact WHERE fact.reported_at >= $1 AND fact.reported_at < $2 AND fact.project_id = $3 AND fact.kind::text = $4 GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $6
