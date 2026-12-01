-- Metrics defined through the API (docs/ANALYTICS.md, "Defining a metric"),
-- one row per version: a change adds a version and never rewrites one, so
-- what a dashboard showed can be explained later. Queries read the latest
-- version of each name. Not derived from events and not state of the
-- control plane: no `record_change` trigger (see 0001).

CREATE TABLE metric_definitions (
    name TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    -- The one project that sees it; NULL for every caller.
    project_id UUID,
    -- A `MetricSpec`, checked against the sources when it was defined.
    definition JSONB NOT NULL,
    defined_by TEXT NOT NULL,
    defined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (name, version)
);
