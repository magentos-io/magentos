-- Scoped secrets: values an organisation, a user, or a project gives the
-- agents working on its tasks, such as a test database URL.
--
-- The values live in the deployment's vault (OpenBao), never here: a row only
-- records that a secret exists, who owns it, how far it may reach on the
-- runner, and the vault's version of its value. No column is secret, so the
-- change log records every one of them.
--
-- A task receives the secrets of its project and of the project's owner, the
-- organisation or the user; the project's win on a shared name.
CREATE TABLE secrets (
    id UUID PRIMARY KEY,
    organization_id UUID REFERENCES organizations(id),
    user_id UUID REFERENCES users(id),
    project_id UUID REFERENCES projects(id),
    -- The environment variable it becomes; `SecretName` holds the full rule.
    name TEXT NOT NULL CHECK (name ~ '^[A-Z_][A-Z0-9_]{0,127}$'),
    -- `checks`: only the checks of `.magentos.toml` see it; `harness`: the
    -- model too.
    exposure TEXT NOT NULL CHECK (exposure IN ('checks', 'harness')),
    version BIGINT NOT NULL CHECK (version > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT secrets_exactly_one_scope_check
        CHECK (num_nonnulls(organization_id, user_id, project_id) = 1)
);

CREATE UNIQUE INDEX secrets_organization_name_idx
    ON secrets (organization_id, name) WHERE organization_id IS NOT NULL;
CREATE UNIQUE INDEX secrets_user_name_idx
    ON secrets (user_id, name) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX secrets_project_name_idx
    ON secrets (project_id, name) WHERE project_id IS NOT NULL;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON secrets
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,organization_id,user_id,project_id');

-- Every time an agent read the values of a task's secrets: which names, under
-- which lease. Only names, never values. Like lease and change history, it
-- outlives the task and the agent, so it has no foreign keys.
CREATE TABLE secret_reads (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL,
    agent_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL CHECK (lease_epoch > 0),
    names TEXT[] NOT NULL,
    read_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX secret_reads_task_id_idx ON secret_reads (task_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON secret_reads
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,task_id,agent_id');
