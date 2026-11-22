-- The analytics service's own database, `magentos_analytics` (see
-- docs/ANALYTICS.md and docs/adr/0001). It learns everything from events, so
-- most of what it keeps can be rebuilt from `raw_events`.
--
-- Two kinds of tables live here:
-- - state that people change, such as metric definitions: each gets the
--   `record_change` trigger below, as in the other services;
-- - derived data (raw events, facts, rollups, projection positions): rebuilt
--   from the events and written by the pipeline only. Logging each of their
--   rows would double every write for no audit value, so they have no trigger,
--   on purpose.
--
-- No column here is secret: projections keep allow-listed fields only.

-- Every change to a state table, attributed to the operation and the holder
-- of the access token that made it.
CREATE TABLE change_log (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    transaction_id BIGINT NOT NULL,
    table_name TEXT NOT NULL,
    record_key TEXT NOT NULL,
    change_kind TEXT NOT NULL CHECK (change_kind IN ('insert', 'update', 'delete')),
    actor TEXT,
    operation TEXT,
    before_state JSONB,
    after_state JSONB,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX change_log_table_record_idx ON change_log (table_name, record_key);

-- TG_ARGV[0]: the key columns, comma separated; TG_ARGV[1]: the secret
-- columns left out of the log.
CREATE FUNCTION record_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    key_columns TEXT[] := string_to_array(TG_ARGV[0], ',');
    hidden_columns TEXT[] := string_to_array(COALESCE(TG_ARGV[1], ''), ',');
    old_row JSONB;
    new_row JSONB;
    before_state JSONB;
    after_state JSONB;
BEGIN
    IF TG_OP <> 'INSERT' THEN
        old_row := to_jsonb(OLD);
        before_state := old_row - hidden_columns;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        new_row := to_jsonb(NEW);
        after_state := new_row - hidden_columns;
    END IF;
    IF before_state = after_state THEN
        RETURN NULL;
    END IF;
    INSERT INTO change_log (
        transaction_id, table_name, record_key, change_kind, actor, operation,
        before_state, after_state
    ) VALUES (
        pg_current_xact_id()::TEXT::BIGINT,
        TG_TABLE_NAME,
        (
            SELECT string_agg(COALESCE(new_row, old_row) ->> column_name, ':' ORDER BY position)
            FROM unnest(key_columns) WITH ORDINALITY AS keys (column_name, position)
        ),
        lower(TG_OP),
        NULLIF(current_setting('magentos.actor', TRUE), ''),
        NULLIF(current_setting('magentos.operation', TRUE), ''),
        before_state,
        after_state
    );
    RETURN NULL;
END;
$$;

-- Every event applied, by its CloudEvents `source` and `id`, which together
-- identify it: a redelivery, or the same event read from the bus and from the
-- control plane's history, is applied once.
CREATE TABLE raw_events (
    source TEXT NOT NULL,
    id TEXT NOT NULL,
    event_type TEXT NOT NULL CHECK (event_type LIKE 'io.magentos.%'),
    subject TEXT NOT NULL,
    aggregate_type TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    sequence BIGINT NOT NULL,
    time TIMESTAMPTZ NOT NULL,
    -- Whether the control plane witnessed it, or a sender reported it.
    trust TEXT NOT NULL CHECK (trust IN ('observed', 'reported')),
    data JSONB NOT NULL,
    applied_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (source, id)
);

-- Rebuilding a projection replays the events of its types in order.
CREATE INDEX raw_events_type_time_idx ON raw_events (event_type, time);
-- Freshness: the last event applied, and how late it came.
CREATE INDEX raw_events_applied_idx ON raw_events (applied_at);
-- Ordered projections read one aggregate's history.
CREATE INDEX raw_events_aggregate_idx ON raw_events (aggregate_type, aggregate_id, sequence);

-- Events refused before they were applied: not a CloudEvent, outside the
-- namespace, or a payload that does not match its type's contract. Kept for
-- an operator to inspect; a fixed sender sends them again under new ids.
CREATE TABLE dead_events (
    source TEXT NOT NULL,
    id TEXT NOT NULL,
    event_type TEXT,
    reason TEXT NOT NULL,
    body JSONB,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (source, id)
);

-- Each projection's version and progress. A projection whose code declares
-- another version is rebuilt from `raw_events`.
CREATE TABLE projection_state (
    name TEXT PRIMARY KEY,
    version INTEGER NOT NULL CHECK (version >= 1),
    status TEXT NOT NULL CHECK (status IN ('live', 'rebuilding')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- How far the backfill from the control plane's history went, so it resumes.
CREATE TABLE backfill_state (
    source TEXT PRIMARY KEY,
    next_after BIGINT NOT NULL CHECK (next_after >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
