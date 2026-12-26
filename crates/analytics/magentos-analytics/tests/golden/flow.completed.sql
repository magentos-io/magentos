SELECT bucket, d0, max(value) FILTER (WHERE metric = 0) AS m0
FROM (
SELECT 0 AS metric, date_trunc('day', fact.occurred_at, 'UTC') AS bucket, fact.repository_id::text AS d0, (count(*))::float8 AS value FROM flow_events fact WHERE fact.occurred_at >= $1 AND fact.occurred_at < $2 AND fact.project_id = $3 AND fact.event_type::text = $4 AND fact.status::text = $5 GROUP BY 2, 3
) facts
GROUP BY 1, 2
ORDER BY 1, 2
LIMIT $6
