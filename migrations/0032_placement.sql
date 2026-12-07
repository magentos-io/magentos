-- Placement: how each project wants its ready tasks matched to runner slots,
-- and what each runner host accepts.
--
-- `placement_policies` keeps every version of a project's policy (strategy,
-- weights, aging, exploration, rules; see `magentos_contracts::placement`):
-- the planner reads the latest, and a reservation names the version it was
-- made under. Setting the same policy again adds no version. No column is
-- secret.
--
-- `runner_hosts.offer` is what a host accepts, which its runner reports when
-- it registers: repositories, a minimum priority, warm repositories only, and
-- the longest wait for a slot. Hard limits no policy overrides. The existing
-- trigger on `runner_hosts` covers it; it is not secret.
CREATE TABLE placement_policies (
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CONSTRAINT placement_policies_version_check CHECK (version > 0),
    policy JSONB NOT NULL
        CONSTRAINT placement_policies_policy_check CHECK (jsonb_typeof(policy) = 'object'),
    defined_by UUID,
    defined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, version)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON placement_policies
    FOR EACH ROW EXECUTE FUNCTION record_change('project_id,version', 'project_id');

ALTER TABLE runner_hosts
    ADD COLUMN offer JSONB NOT NULL DEFAULT '{}'
        CONSTRAINT runner_hosts_offer_check CHECK (jsonb_typeof(offer) = 'object');
