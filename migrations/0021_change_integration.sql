-- Pull-request integration: what the worker observed and did for a change,
-- and what the operator decided about it.
--
-- A change stays an immutable record of what the agent published; everything
-- learned afterwards hangs off it here. The worker opens one pull request per
-- change, records the latest run of each check on the result commit as
-- evidence, and merges the pull request pinned to that commit once the
-- evidence passes and the repository's policy has the approvals it requires.
-- Each table is filed under its change and the change's task, so a task's
-- history shows its whole integration.

-- The policy of a repository's integrations. One approval by default: merging
-- writes to the target branch, so nothing lands without a person unless the
-- operator lowers it to zero.
ALTER TABLE repositories
    ADD COLUMN required_approvals INTEGER NOT NULL DEFAULT 1
        CONSTRAINT repositories_required_approvals_check
        CHECK (required_approvals BETWEEN 0 AND 10),
    ADD COLUMN merge_method TEXT NOT NULL DEFAULT 'merge'
        CONSTRAINT repositories_merge_method_check
        CHECK (merge_method IN ('merge', 'squash', 'rebase'));

-- The pull request that carries a change, and how its integration ended.
CREATE TABLE change_integrations (
    change_id UUID PRIMARY KEY REFERENCES changes(id) ON DELETE CASCADE,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    pull_request_number BIGINT NOT NULL CHECK (pull_request_number > 0),
    pull_request_url TEXT NOT NULL,
    target_branch TEXT NOT NULL CHECK (char_length(target_branch) BETWEEN 1 AND 255),
    -- Commit the merge produced on the target branch.
    merge_sha TEXT CHECK (merge_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    -- Why the change left the path early, in words, such as which check failed.
    outcome TEXT CHECK (char_length(outcome) <= 500),
    opened_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    observed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    merged_at TIMESTAMPTZ
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON change_integrations
    FOR EACH ROW EXECUTE FUNCTION record_change('change_id', 'change_id,task_id');

-- The latest run of each check on a change's result commit: the evidence.
CREATE TABLE change_checks (
    change_id UUID NOT NULL REFERENCES changes(id) ON DELETE CASCADE,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 255),
    commit_sha TEXT NOT NULL CHECK (commit_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    app_slug TEXT,
    status TEXT NOT NULL CHECK (status IN ('queued', 'in_progress', 'completed')),
    conclusion TEXT CHECK (conclusion IN (
        'success', 'failure', 'neutral', 'cancelled', 'skipped', 'timed_out',
        'action_required', 'stale', 'unknown'
    )),
    completed_at TIMESTAMPTZ,
    observed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (change_id, name)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON change_checks
    FOR EACH ROW EXECUTE FUNCTION record_change('change_id,name', 'change_id,task_id');

-- An operator's verdict on a change. Approvals count toward the repository's
-- policy; one rejection ends the change.
CREATE TABLE change_reviews (
    id UUID PRIMARY KEY,
    change_id UUID NOT NULL REFERENCES changes(id) ON DELETE CASCADE,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    verdict TEXT NOT NULL CHECK (verdict IN ('approved', 'rejected')),
    -- The user the operator acted as, when it named one.
    user_id UUID,
    note TEXT CHECK (char_length(note) <= 2000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX change_reviews_change_idx ON change_reviews (change_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON change_reviews
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'change_id,task_id');
