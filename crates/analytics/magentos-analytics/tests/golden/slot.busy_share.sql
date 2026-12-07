SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.at, 'UTC') AS bucket, fact.agent_id::text AS d0, (count(*) FILTER (WHERE fact.state::text = $4)::float8 / NULLIF(count(*), 0))::float8 AS value FROM availability fact WHERE fact.at >= $1 AND fact.at < $2 AND fact.project_id = $3 GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $5
