-- The history of an environment (ADR 0017): every change to its settings, its
-- variables, or the list of its secrets leaves a revision, so a person can see
-- what changed and roll the variables and settings back.
--
-- A trigger on `environments` writes the snapshot whenever the row is created
-- or its `revision` rises, in the same transaction as the change, so no write
-- path can skip it. A snapshot holds the settings, the variables with their
-- values (they are not secret), and the secrets by name, exposure, and
-- version, never a value: those stay in the vault. No column of this table is
-- secret; `snapshot` is kept out of the change log only because it repeats
-- what the rows already log.
CREATE TABLE environment_revisions (
    environment_id UUID NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    revision BIGINT NOT NULL CONSTRAINT environment_revisions_revision_check CHECK (revision > 0),
    snapshot JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (environment_id, revision)
);

CREATE FUNCTION snapshot_environment() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.revision = OLD.revision THEN
        RETURN NEW;
    END IF;
    INSERT INTO environment_revisions (environment_id, revision, snapshot)
    VALUES (
        NEW.id,
        NEW.revision,
        jsonb_build_object(
            'settings', jsonb_build_object(
                'description', NEW.description,
                'agent_variables', NEW.agent_variables,
                'agent_secrets', NEW.agent_secrets,
                'require_trusted_host', NEW.require_trusted_host
            ),
            'variables', COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object('name', v.name, 'value', v.value, 'exposure', v.exposure)
                    ORDER BY v.name)
                FROM variables v
                WHERE v.environment = NEW.name
                  AND v.organization_id IS NOT DISTINCT FROM NEW.organization_id
                  AND v.user_id IS NOT DISTINCT FROM NEW.user_id
                  AND v.project_id IS NOT DISTINCT FROM NEW.project_id
                  AND v.repository_id IS NOT DISTINCT FROM NEW.repository_id
            ), '[]'::jsonb),
            'secrets', COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object('name', s.name, 'exposure', s.exposure, 'version', s.version)
                    ORDER BY s.name)
                FROM secrets s
                WHERE s.environment = NEW.name
                  AND s.organization_id IS NOT DISTINCT FROM NEW.organization_id
                  AND s.user_id IS NOT DISTINCT FROM NEW.user_id
                  AND s.project_id IS NOT DISTINCT FROM NEW.project_id
                  AND s.repository_id IS NOT DISTINCT FROM NEW.repository_id
            ), '[]'::jsonb)
        )
    );
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER snapshot AFTER INSERT OR UPDATE ON environments
    FOR EACH ROW EXECUTE FUNCTION snapshot_environment();

-- Environments that already exist get the revision they hold as their first.
INSERT INTO environment_revisions (environment_id, revision, snapshot)
SELECT e.id, e.revision, jsonb_build_object(
    'settings', jsonb_build_object(
        'description', e.description,
        'agent_variables', e.agent_variables,
        'agent_secrets', e.agent_secrets,
        'require_trusted_host', e.require_trusted_host),
    'variables', '[]'::jsonb,
    'secrets', '[]'::jsonb)
FROM environments e;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON environment_revisions
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'environment_id,revision', 'environment_id', 'snapshot');
