-- `POST /v1/tasks/next` claims the first eligible task in the order highest
-- priority, then oldest, then lowest id. This index holds the candidates in
-- that order, so the pick walks it and stops at the first eligible row instead
-- of sorting every claimable task. No column changes, so nothing is logged.
CREATE INDEX tasks_next_idx ON tasks (priority DESC, created_at, id)
    WHERE status IN ('ready', 'claimed');
