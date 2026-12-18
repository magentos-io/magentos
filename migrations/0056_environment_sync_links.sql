-- Sync links: an environment of a scope (or its base layer) mirrored to or from
-- a repository of an external platform, with one source (ADR 0017).
--
-- `direction` says which side is the source: `push` changes the platform,
-- `pull` changes Magentos. `prune` lets a run delete from the destination what
-- the source lacks; it is off by default. The connection holds the
-- credential; no column here is secret. `last_*` record the latest run.
CREATE TABLE environment_sync_links (
    id UUID PRIMARY KEY,
    organization_id UUID REFERENCES organizations(id) ON DELETE CASCADE,
    user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    repository_id UUID REFERENCES repositories(id) ON DELETE CASCADE,
    environment TEXT
        CONSTRAINT environment_sync_links_environment_check
        CHECK (environment IS NULL OR environment ~ '^[a-z][a-z0-9-]{0,62}$'),
    connection_id UUID NOT NULL REFERENCES connections(id) ON DELETE CASCADE,
    repository TEXT NOT NULL
        CONSTRAINT environment_sync_links_repository_check
        CHECK (repository ~ '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$' AND char_length(repository) <= 200),
    remote_environment TEXT
        CONSTRAINT environment_sync_links_remote_environment_check
        CHECK (remote_environment IS NULL OR (char_length(remote_environment) BETWEEN 1 AND 200)),
    direction TEXT NOT NULL
        CONSTRAINT environment_sync_links_direction_check CHECK (direction IN ('push', 'pull')),
    prune BOOLEAN NOT NULL DEFAULT FALSE,
    last_run_at TIMESTAMPTZ,
    last_status TEXT
        CONSTRAINT environment_sync_links_status_check
        CHECK (last_status IS NULL OR last_status IN ('ok', 'failed')),
    last_error TEXT
        CONSTRAINT environment_sync_links_error_check
        CHECK (last_error IS NULL OR char_length(last_error) <= 2000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT environment_sync_links_exactly_one_scope_check
        CHECK (num_nonnulls(organization_id, user_id, project_id, repository_id) = 1)
);
CREATE INDEX environment_sync_links_organization_idx
    ON environment_sync_links (organization_id) WHERE organization_id IS NOT NULL;
CREATE INDEX environment_sync_links_user_idx
    ON environment_sync_links (user_id) WHERE user_id IS NOT NULL;
CREATE INDEX environment_sync_links_project_idx
    ON environment_sync_links (project_id) WHERE project_id IS NOT NULL;
CREATE INDEX environment_sync_links_repository_idx
    ON environment_sync_links (repository_id) WHERE repository_id IS NOT NULL;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON environment_sync_links
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,organization_id,user_id,project_id,repository_id,connection_id',
        'last_run_at');
