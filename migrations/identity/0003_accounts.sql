-- People's accounts move to the identity service, which tells the control
-- plane about each through events from its own outbox.

-- An account is invited by an operator (or imported from the control plane's
-- users), and becomes active on its first sign-in. Its id is the user id the
-- control plane uses as a project or connection owner.
CREATE TABLE accounts (
    user_id UUID PRIMARY KEY,
    -- Lower-case; absent only for a user imported without one.
    email TEXT UNIQUE CHECK (email IS NULL OR email = lower(email)),
    display_name TEXT NOT NULL CHECK (btrim(display_name) <> ''),
    status TEXT NOT NULL DEFAULT 'invited'
        CHECK (status IN ('invited', 'active', 'disabled')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    activated_at TIMESTAMPTZ,
    disabled_at TIMESTAMPTZ,
    -- Set when the control plane deletes the user: the row stays, so the id
    -- is never reused, but the account is gone from every answer.
    deleted_at TIMESTAMPTZ,
    CHECK ((status = 'disabled') = (disabled_at IS NOT NULL))
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON accounts
    FOR EACH ROW EXECUTE FUNCTION record_change('user_id');

-- Events waiting for, or already given to, the event bus. A row is written in
-- the transaction that made the change, and published after it commits.
CREATE TABLE outbox (
    position BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_type TEXT NOT NULL,
    aggregate_type TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    -- Position in the aggregate's history, from 1.
    sequence BIGINT NOT NULL,
    payload JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- A publisher holds the row until then; another may take it after.
    claimed_until TIMESTAMPTZ,
    attempts INTEGER NOT NULL DEFAULT 0,
    published_at TIMESTAMPTZ,
    UNIQUE (aggregate_type, aggregate_id, sequence)
);

CREATE INDEX outbox_unpublished_idx ON outbox (position) WHERE published_at IS NULL;
