-- What an agent runs on. `harness` is the program that drives the model (such as
-- `codex-cli` or `opencode`) and `model` is what it calls (such as
-- `qwen3-coder-30b`). Both are free text set by the operator and are
-- declarations, not proofs: Magentos never calls a model, so it cannot check
-- them, and no authorization decision reads them.
--
-- The profile is copied onto the lease at claim and onto the change at propose,
-- so a report keeps attributing work to what produced it after the agent is
-- upgraded. The existing `record_change` triggers on `agents`, `leases`, and
-- `changes` already cover the new columns, and none of them is secret.
ALTER TABLE agents
    ADD COLUMN harness TEXT CHECK (harness IS NULL
        OR (btrim(harness) <> '' AND char_length(harness) <= 100)),
    ADD COLUMN model TEXT CHECK (model IS NULL
        OR (btrim(model) <> '' AND char_length(model) <= 100));

ALTER TABLE leases
    ADD COLUMN holder_harness TEXT,
    ADD COLUMN holder_model TEXT;

ALTER TABLE changes
    ADD COLUMN agent_harness TEXT,
    ADD COLUMN agent_model TEXT;

-- A change is frozen once proposed; its attribution is part of that record.
CREATE OR REPLACE FUNCTION reject_change_rewrite() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.id, NEW.task_id, NEW.proposed_by, NEW.lease_epoch, NEW.base_sha,
        NEW.result_sha, NEW.branch, NEW.created_at, NEW.agent_harness, NEW.agent_model)
       IS DISTINCT FROM
       (OLD.id, OLD.task_id, OLD.proposed_by, OLD.lease_epoch, OLD.base_sha,
        OLD.result_sha, OLD.branch, OLD.created_at, OLD.agent_harness, OLD.agent_model)
    THEN
        RAISE EXCEPTION 'a proposed change is immutable except for its status'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END;
$$;
