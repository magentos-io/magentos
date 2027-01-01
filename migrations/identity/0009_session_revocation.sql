-- A person can end a session a connected client holds, from the console.
ALTER TABLE sessions
    DROP CONSTRAINT sessions_revoked_reason_check,
    ADD CONSTRAINT sessions_revoked_reason_check
        CHECK (revoked_reason IN ('logout', 'reused', 'account_disabled', 'revoked'));
