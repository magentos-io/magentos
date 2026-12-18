-- Subtasks (see `magentos_contracts::tasks::MAX_SUBTASK_DEPTH`): a task may
-- have a parent in the same repository.
--
-- A parent with subtasks that are not finished is not claimable (the claim
-- check and `tasks/next` share `unfinished_prerequisites`), and it completes
-- when its subtasks do: the trigger below does it in the transaction that
-- finishes the last one, so no path skips it. Deleting a parent leaves its
-- subtasks as top-level tasks. The storage code checks that parent and child
-- share a repository and that the tree stays within its depth.
ALTER TABLE tasks ADD COLUMN parent_task_id UUID REFERENCES tasks(id) ON DELETE SET NULL;
ALTER TABLE tasks ADD CONSTRAINT tasks_parent_not_self_check
    CHECK (parent_task_id IS NULL OR parent_task_id <> id);
CREATE INDEX tasks_parent_idx ON tasks (parent_task_id) WHERE parent_task_id IS NOT NULL;

-- Design, plan, and orchestrate tasks are read-only work for agents with the
-- matching duty.
ALTER TABLE tasks DROP CONSTRAINT tasks_kind_check;
ALTER TABLE tasks ADD CONSTRAINT tasks_kind_check
    CHECK (kind IN ('work', 'discussion', 'test', 'review', 'design', 'plan', 'orchestrate'));

-- A parent completes when every subtask is completed or cancelled and at least
-- one completed; it is cancelled when every subtask was. A failed or blocked
-- subtask keeps it open for a person to decide.
CREATE FUNCTION rollup_task_parent() RETURNS trigger AS $$
DECLARE
    open_children INTEGER;
    done_children INTEGER;
BEGIN
    IF NEW.parent_task_id IS NULL OR NEW.status NOT IN ('completed', 'cancelled') THEN
        RETURN NEW;
    END IF;
    SELECT count(*) FILTER (WHERE status NOT IN ('completed', 'cancelled')),
           count(*) FILTER (WHERE status = 'completed')
      INTO open_children, done_children
      FROM tasks WHERE parent_task_id = NEW.parent_task_id;
    IF open_children = 0 THEN
        UPDATE tasks
           SET status = CASE WHEN done_children > 0 THEN 'completed' ELSE 'cancelled' END,
               version = version + 1
         WHERE id = NEW.parent_task_id
           AND status NOT IN ('completed', 'cancelled');
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER rollup_parent AFTER UPDATE OF status ON tasks
    FOR EACH ROW WHEN (NEW.status IS DISTINCT FROM OLD.status)
    EXECUTE FUNCTION rollup_task_parent();
