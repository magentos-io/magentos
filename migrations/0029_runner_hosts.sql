-- Runner hosts: the machines `magentos run` works on, and which one each agent
-- runs on. A host's capacity (cores, memory, accelerators) is shared by all
-- of its agents, even across projects, so placement must count it once per
-- host and never once per agent.
--
-- The host chooses its own ID and keeps it between runs. An agent registers
-- the host with its own token, which links the agent to it. The host belongs
-- to the owner of that agent's project, or to the project itself when the
-- project has no owner, and only agents of projects with the same owner may
-- register it again: an agent cannot join another tenant's host.
--
-- `hardware`, `capacity`, and `software` are what the host reports about
-- itself, string to string. Runners are untrusted: these facts may restrict
-- where work goes, never widen what an agent may do.
--
-- No column is secret. `reported_at` moves at each run's start and is left out
-- of the change log, so a run that changes nothing logs nothing.
CREATE TABLE runner_hosts (
    id UUID PRIMARY KEY,
    organization_id UUID REFERENCES organizations(id) ON DELETE CASCADE,
    user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL
        CONSTRAINT runner_hosts_name_check
        CHECK (btrim(name) <> '' AND char_length(name) <= 100),
    hardware JSONB NOT NULL DEFAULT '{}'
        CONSTRAINT runner_hosts_hardware_check CHECK (jsonb_typeof(hardware) = 'object'),
    capacity JSONB NOT NULL DEFAULT '{}'
        CONSTRAINT runner_hosts_capacity_check CHECK (jsonb_typeof(capacity) = 'object'),
    software JSONB NOT NULL DEFAULT '{}'
        CONSTRAINT runner_hosts_software_check CHECK (jsonb_typeof(software) = 'object'),
    registered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    reported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT runner_hosts_owner_check
        CHECK (num_nonnulls(organization_id, user_id, project_id) = 1)
);

CREATE INDEX runner_hosts_reported_at_idx ON runner_hosts (reported_at DESC);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON runner_hosts
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,organization_id,user_id,project_id', 'reported_at');

-- The host an agent last said it runs on. The existing trigger on `agents`
-- covers it.
ALTER TABLE agents
    ADD COLUMN host_id UUID REFERENCES runner_hosts(id) ON DELETE SET NULL;

CREATE INDEX agents_host_id_idx ON agents (host_id) WHERE host_id IS NOT NULL;
