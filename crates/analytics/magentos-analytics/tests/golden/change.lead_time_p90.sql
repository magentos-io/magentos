SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.ended_at, 'UTC') AS bucket, fact.repository_id::text AS d0, (percentile_cont($5::float8) WITHIN GROUP (ORDER BY fact.lead_seconds))::float8 AS value FROM changes fact WHERE fact.ended_at >= $1 AND fact.ended_at < $2 AND fact.project_id = $3 AND fact.status::text = $4 GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $6
