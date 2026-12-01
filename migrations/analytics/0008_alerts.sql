-- Alert rules, where each stands, and the outbox of the service's own
-- events (docs/ANALYTICS.md, "Alerts").
--
-- Rules are state people change, with the `record_change` trigger (see
-- 0001), as metric definitions and prices should have had from 0006 and
-- 0007. What the service writes for itself (rule states, the outbox,
-- estimate publications) has none: logging it would double each write.

-- One row per version; a NULL definition is a removal. The evaluator reads
-- the latest version of each name.
CREATE TABLE alert_rules (
    name TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    project_id UUID,
    -- An `AlertRuleSpec`.
    definition JSONB,
    defined_by TEXT NOT NULL,
    defined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (name, version)
);

-- Where each rule stands, by name: a new version keeps it.
CREATE TABLE alert_states (
    name TEXT PRIMARY KEY,
    -- The aggregate of the rule's events, and their last sequence.
    id UUID NOT NULL DEFAULT gen_random_uuid(),
    sequence BIGINT NOT NULL DEFAULT 0,
    firing BOOLEAN NOT NULL DEFAULT FALSE,
    since TIMESTAMPTZ,
    value FLOAT8,
    evaluated_at TIMESTAMPTZ
);

-- The service's events, published to the control plane's stream as the
-- identity service publishes its own (see migrations/identity/0003).
CREATE TABLE outbox (
    position BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_type TEXT NOT NULL,
    aggregate_type TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    sequence BIGINT NOT NULL,
    payload JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    claimed_until TIMESTAMPTZ,
    attempts INTEGER NOT NULL DEFAULT 0,
    published_at TIMESTAMPTZ
);

CREATE INDEX outbox_unpublished_idx ON outbox (position) WHERE published_at IS NULL;

-- Each project's estimates were last published for attempts ended until
-- this moment.
CREATE TABLE estimate_publications (
    project_id UUID PRIMARY KEY,
    through TIMESTAMPTZ NOT NULL,
    -- The last sequence of the project's estimate events.
    sequence BIGINT NOT NULL DEFAULT 0
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON alert_rules
    FOR EACH ROW EXECUTE FUNCTION record_change('name,version');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON metric_definitions
    FOR EACH ROW EXECUTE FUNCTION record_change('name,version');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON prices
    FOR EACH ROW EXECUTE FUNCTION record_change('price_id');
