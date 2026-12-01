-- What model tokens cost (docs/ANALYTICS.md, "Cost"). Prices are versioned
-- by the moment they apply from: usage is costed at the price in force when
-- it happened, so a new price never rewrites past costs. Built-in list
-- prices are written by the service at startup; administrators add others
-- through the API, which win over a built-in price from the same moment.
-- Not derived from events, but not state of the control plane either: no
-- `record_change` trigger (see 0001).

CREATE TABLE prices (
    price_id UUID PRIMARY KEY,
    model TEXT NOT NULL,
    valid_from TIMESTAMPTZ NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('built_in', 'defined')),
    -- US dollars per million tokens.
    input_per_mtok NUMERIC(14, 6) NOT NULL CHECK (input_per_mtok >= 0),
    output_per_mtok NUMERIC(14, 6) NOT NULL CHECK (output_per_mtok >= 0),
    cache_read_per_mtok NUMERIC(14, 6) NOT NULL CHECK (cache_read_per_mtok >= 0),
    cache_write_per_mtok NUMERIC(14, 6) NOT NULL CHECK (cache_write_per_mtok >= 0),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (model, valid_from, origin)
);

-- Usage with the price in force when it happened, and what it cost; both
-- are NULL for a model without a price. Columns are added at the end, as
-- CREATE OR REPLACE VIEW requires.
CREATE OR REPLACE VIEW usage WITH (security_invoker = true) AS
SELECT usage.task_id, usage.lease_epoch, attempt.project_id, attempt.repository_id,
       usage.agent_id, attempt.harness, usage.model, usage.at, usage.trust,
       usage.input_tokens::float8 AS input_tokens,
       usage.output_tokens::float8 AS output_tokens,
       usage.cache_read_tokens::float8 AS cache_read_tokens,
       usage.cache_write_tokens::float8 AS cache_write_tokens,
       (usage.input_tokens + usage.output_tokens + usage.cache_read_tokens
        + usage.cache_write_tokens)::float8 AS total_tokens,
       price.price_id,
       ((usage.input_tokens * price.input_per_mtok
         + usage.output_tokens * price.output_per_mtok
         + usage.cache_read_tokens * price.cache_read_per_mtok
         + usage.cache_write_tokens * price.cache_write_per_mtok) / 1000000)::float8 AS cost_usd
FROM fact_usage usage
JOIN attempts attempt
  ON attempt.task_id = usage.task_id AND attempt.lease_epoch = usage.lease_epoch
LEFT JOIN LATERAL (
    SELECT * FROM prices
    WHERE prices.model = usage.model AND prices.valid_from <= usage.at
    ORDER BY prices.valid_from DESC, (prices.origin = 'defined') DESC
    LIMIT 1
) price ON TRUE;

GRANT SELECT ON prices TO magentos_analytics_reader;
