CREATE TABLE projects (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE repositories (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id),
    name TEXT NOT NULL,
    git_remote_url TEXT NOT NULL,
    default_ref TEXT NOT NULL DEFAULT 'refs/heads/main',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (project_id, name)
);

CREATE TABLE tasks (
    id UUID PRIMARY KEY,
    repository_id UUID NOT NULL REFERENCES repositories(id),
    title TEXT NOT NULL,
    base_sha TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN (
        'ready', 'claimed', 'running', 'blocked',
        'change_proposed', 'completed', 'failed'
    )),
    version BIGINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE leases (
    resource_type TEXT NOT NULL,
    resource_id UUID NOT NULL,
    holder_id UUID NOT NULL,
    epoch BIGINT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (resource_type, resource_id)
);

CREATE TABLE idempotency_keys (
    key TEXT PRIMARY KEY,
    request_hash TEXT NOT NULL,
    response_status SMALLINT NOT NULL,
    response_body JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    aggregate_type TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    sequence BIGINT NOT NULL,
    event_type TEXT NOT NULL,
    payload JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (aggregate_type, aggregate_id, sequence)
);

CREATE TABLE outbox (
    id UUID PRIMARY KEY,
    event_id BIGINT NOT NULL REFERENCES events(id),
    published_at TIMESTAMPTZ
);

CREATE INDEX tasks_repository_status_idx ON tasks (repository_id, status);
CREATE INDEX leases_expires_at_idx ON leases (expires_at);
CREATE INDEX outbox_unpublished_idx ON outbox (id) WHERE published_at IS NULL;
