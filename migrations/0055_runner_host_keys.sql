-- A runner host's identity key and whether an operator trusts it (ADR 0019).
--
-- The host makes an Ed25519 key once and registers the public half; the first
-- key registered for a host id is kept and cannot be replaced by a later
-- registration, so a stolen agent token cannot swap in its own. An operator
-- marks the host trusted after checking the key's fingerprint; a trusted host
-- is one whose signature the server accepts before sealing secrets to a key
-- the runner made. Neither column is secret: the public key is public.
ALTER TABLE runner_hosts
    ADD COLUMN public_key BYTEA
        CONSTRAINT runner_hosts_public_key_check
        CHECK (public_key IS NULL OR octet_length(public_key) = 32),
    ADD COLUMN trusted_at TIMESTAMPTZ,
    ADD COLUMN trusted_by UUID REFERENCES users(id),
    ADD CONSTRAINT runner_hosts_trusted_needs_key_check
        CHECK (trusted_at IS NULL OR public_key IS NOT NULL);
