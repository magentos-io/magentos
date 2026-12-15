SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.evaluated_at, 'UTC') AS bucket, fact.repository_id::text AS d0, (count(*))::float8 AS value FROM guardrail_nodes fact WHERE fact.evaluated_at >= $1 AND fact.evaluated_at < $2 AND fact.project_id = $3 AND fact.result::text = ANY($4) GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $5
