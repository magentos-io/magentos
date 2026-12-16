-- Verification: tests and reviews of a change by agents and operators (see
-- `magentos_domain::verification` and docs/adr/0009).
--
-- `verification_settings` keeps every version of one scope's settings, like
-- `guardrail_sets`. `scope_id` has no foreign key because it points at one of
-- three tables. No column is secret.
CREATE TABLE verification_settings (
    scope TEXT NOT NULL CONSTRAINT verification_settings_scope_check
        CHECK (scope IN ('organization', 'project', 'repository')),
    scope_id UUID NOT NULL,
    version INTEGER NOT NULL CONSTRAINT verification_settings_version_check CHECK (version > 0),
    settings JSONB NOT NULL
        CONSTRAINT verification_settings_settings_check CHECK (jsonb_typeof(settings) = 'object'),
    defined_by UUID,
    defined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (scope, scope_id, version)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON verification_settings
    FOR EACH ROW EXECUTE FUNCTION record_change('scope,scope_id,version', 'scope_id');

-- An agent can review too: who, which commit, and what it found. Operators'
-- reviews keep `reviewer_kind = 'human'` and no commit, which `judge` reads as
-- a review of the change's current commit.
ALTER TABLE change_reviews
    ADD COLUMN reviewer_kind TEXT NOT NULL DEFAULT 'human'
        CONSTRAINT change_reviews_reviewer_kind_check CHECK (reviewer_kind IN ('human', 'agent')),
    ADD COLUMN agent_id UUID,
    ADD COLUMN commit_sha TEXT,
    ADD COLUMN findings JSONB NOT NULL DEFAULT '[]'
        CONSTRAINT change_reviews_findings_check CHECK (jsonb_typeof(findings) = 'array');

-- The result of a test: every check of a commit, and where it ran.
CREATE TABLE change_tests (
    id UUID PRIMARY KEY,
    change_id UUID NOT NULL REFERENCES changes(id) ON DELETE CASCADE,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    agent_id UUID,
    commit_sha TEXT NOT NULL,
    isolation TEXT NOT NULL CONSTRAINT change_tests_isolation_check
        CHECK (isolation IN ('container', 'worktree')),
    -- [{name, status: running|passed|failed|skipped, tail, duration_ms}]
    checks JSONB NOT NULL DEFAULT '[]'
        CONSTRAINT change_tests_checks_check CHECK (jsonb_typeof(checks) = 'array'),
    image_digest TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX change_tests_change_idx ON change_tests (change_id, created_at);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON change_tests
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'change_id,task_id');

-- A task reports one result per commit, replaced as the test progresses.
CREATE UNIQUE INDEX change_tests_task_commit_idx ON change_tests (task_id, commit_sha);

-- Verification tasks are tasks: a test or a review of one change. They carry
-- the change they verify, and matching reads their role and author exclusion
-- from tags like any other requirement.
ALTER TABLE tasks DROP CONSTRAINT tasks_kind_check;
ALTER TABLE tasks ADD CONSTRAINT tasks_kind_check
    CHECK (kind IN ('work', 'discussion', 'test', 'review'));
ALTER TABLE tasks ADD COLUMN verifies_change_id UUID REFERENCES changes(id) ON DELETE CASCADE;
CREATE INDEX tasks_verifies_change_idx ON tasks (verifies_change_id)
    WHERE verifies_change_id IS NOT NULL;
