-- A change is the result an agent published for a task: an immutable pair of the
-- task's base commit and a result commit on a branch. Only `status` and
-- `version` move after it is proposed. Evidence and integrations, added later,
-- hang off a change; the change itself never records an outcome of its own.
--
-- Commits are stored lower-case so one commit has one spelling and the unique
-- key below cannot be sidestepped by case.
CREATE TABLE changes (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tasks(id),
    proposed_by UUID NOT NULL,
    lease_epoch BIGINT NOT NULL CHECK (lease_epoch >= 1),
    base_sha TEXT NOT NULL CHECK (base_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    result_sha TEXT NOT NULL CHECK (result_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    branch TEXT NOT NULL CHECK (char_length(branch) BETWEEN 1 AND 255),
    status TEXT NOT NULL DEFAULT 'proposed' CHECK (status IN (
        'proposed', 'validating', 'validated', 'integrated', 'stale', 'rejected'
    )),
    version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT changes_same_hash_algorithm_check
        CHECK (char_length(base_sha) = char_length(result_sha)),
    CONSTRAINT changes_result_advances_base_check CHECK (result_sha <> base_sha),
    UNIQUE (task_id, result_sha)
);

-- A task has at most one open change at a time, so two concurrent proposals
-- cannot both succeed. The status list mirrors `ChangeStatus::is_open` in the
-- domain crate.
CREATE UNIQUE INDEX changes_one_open_per_task_idx ON changes (task_id)
    WHERE status IN ('proposed', 'validating', 'validated');

-- The proposal is a record of what the agent published, so everything but the
-- lifecycle columns is frozen. Like the change log's append-only guard, this
-- stops application mistakes, not a database administrator.
CREATE FUNCTION reject_change_rewrite() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.id, NEW.task_id, NEW.proposed_by, NEW.lease_epoch, NEW.base_sha,
        NEW.result_sha, NEW.branch, NEW.created_at)
       IS DISTINCT FROM
       (OLD.id, OLD.task_id, OLD.proposed_by, OLD.lease_epoch, OLD.base_sha,
        OLD.result_sha, OLD.branch, OLD.created_at)
    THEN
        RAISE EXCEPTION 'a proposed change is immutable except for its status'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER changes_immutable BEFORE UPDATE ON changes
    FOR EACH ROW EXECUTE FUNCTION reject_change_rewrite();

-- No column holds secret material, so nothing is hidden from the log. A change
-- is filed under its own ID and its task's.
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON changes
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,task_id');
