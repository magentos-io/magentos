-- Task management: source-agnostic tasks, dependencies, scoped idempotency,
-- and an outbox that can carry both event-bus and tracker write-back work.

ALTER TABLE tasks
    ADD COLUMN source_kind TEXT NOT NULL DEFAULT 'internal',
    ADD COLUMN description TEXT NOT NULL DEFAULT '',
    ADD COLUMN priority INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    ADD COLUMN max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts > 0);

ALTER TABLE tasks DROP CONSTRAINT tasks_status_check;
ALTER TABLE tasks ADD CONSTRAINT tasks_status_check CHECK (status IN (
    'ready', 'claimed', 'running', 'blocked',
    'change_proposed', 'completed', 'failed', 'cancelled'
));

-- Links a Magentos task to a ticket owned by an external tracker. Magentos
-- remains authoritative for execution state; the link only identifies the
-- ticket and records which version of its planning fields was last mirrored.
CREATE TABLE task_external_links (
    task_id UUID PRIMARY KEY REFERENCES tasks(id),
    provider TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    external_id TEXT NOT NULL,
    url TEXT,
    external_version TEXT,
    last_synced_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (provider, connection_id, external_id)
);

CREATE TABLE task_dependencies (
    task_id UUID NOT NULL REFERENCES tasks(id),
    depends_on_task_id UUID NOT NULL REFERENCES tasks(id),
    PRIMARY KEY (task_id, depends_on_task_id),
    CHECK (task_id <> depends_on_task_id)
);

CREATE INDEX task_dependencies_depends_on_idx ON task_dependencies (depends_on_task_id);

-- Idempotency keys are unique per operation, so one key cannot collide across
-- unrelated endpoints. Rows written before this migration keep a legacy scope
-- that no operation uses, so they are never replayed.
ALTER TABLE idempotency_keys ADD COLUMN scope TEXT NOT NULL DEFAULT 'legacy';
ALTER TABLE idempotency_keys ALTER COLUMN scope DROP DEFAULT;
ALTER TABLE idempotency_keys DROP CONSTRAINT idempotency_keys_pkey;
ALTER TABLE idempotency_keys ADD PRIMARY KEY (scope, key);

ALTER TABLE outbox
    ADD COLUMN destination TEXT NOT NULL DEFAULT 'event_bus',
    ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now();

DROP INDEX outbox_unpublished_idx;
CREATE INDEX outbox_unpublished_idx ON outbox (destination, next_attempt_at)
    WHERE published_at IS NULL;
