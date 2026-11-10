-- Commit order of the change log, so that readers can follow it live.
--
-- `change_log.id` is taken when a row is inserted, not when its transaction
-- commits, and concurrent transactions commit out of that order. A reader that
-- remembers the last id it saw would skip a row whose transaction commits after
-- a later one. Every transaction that writes the log therefore records one
-- `change_log_commits` row as it commits, and its `position` is the cursor.
--
-- Positions follow commit order: the deferred trigger takes one transaction
-- advisory lock before taking a position, and holds it until the commit ends.
-- A reader that sees position N can never later see a smaller one; a position
-- whose transaction failed to commit is a gap that stays empty. The price is
-- that writing transactions commit one at a time.
CREATE TABLE change_log_commits (
    position BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    transaction_id BIGINT NOT NULL UNIQUE,
    committed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX change_log_transaction_id_idx ON change_log (transaction_id);

-- History written before this migration, in the order its transactions began
-- writing. Those transactions have all committed, so the order only needs to
-- be stable.
INSERT INTO change_log_commits (position, transaction_id, committed_at)
OVERRIDING SYSTEM VALUE
SELECT row_number() OVER (ORDER BY min(id)), transaction_id, max(occurred_at)
FROM change_log
GROUP BY transaction_id;

SELECT setval(
    pg_get_serial_sequence('change_log_commits', 'position'),
    COALESCE((SELECT max(position) FROM change_log_commits), 0) + 1,
    false
);

-- Runs at commit for every log row the transaction wrote; only the first call
-- does anything. Listeners on `io.magentos.change_log` receive the position
-- once the commit is visible, in commit order.
CREATE FUNCTION record_commit() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    commit_position BIGINT;
BEGIN
    IF current_setting('magentos.commit_position', TRUE) <> '' THEN
        RETURN NULL;
    END IF;

    PERFORM pg_advisory_xact_lock(hashtextextended('io.magentos.change_log_commits', 0));
    INSERT INTO change_log_commits (transaction_id)
    VALUES (pg_current_xact_id()::TEXT::BIGINT)
    RETURNING position INTO commit_position;
    PERFORM set_config('magentos.commit_position', commit_position::TEXT, TRUE);
    PERFORM pg_notify('io.magentos.change_log', commit_position::TEXT);
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER record_commit AFTER INSERT ON change_log
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION record_commit();

CREATE TRIGGER change_log_commits_append_only BEFORE UPDATE OR DELETE ON change_log_commits
    FOR EACH ROW EXECUTE FUNCTION reject_change_log_rewrite();
CREATE TRIGGER change_log_commits_no_truncate BEFORE TRUNCATE ON change_log_commits
    FOR EACH STATEMENT EXECUTE FUNCTION reject_change_log_rewrite();
