-- Secrets reach one more scope, the repository, and may belong to an
-- environment (0050). The base layer of a scope has no environment.
--
-- A name is now unique per scope and environment. The values stay in the
-- vault, so no column here is secret, as in 0027.
ALTER TABLE secrets
    ADD COLUMN repository_id UUID REFERENCES repositories(id),
    ADD COLUMN environment TEXT
        CONSTRAINT secrets_environment_check
        CHECK (environment IS NULL OR environment ~ '^[a-z][a-z0-9-]{0,62}$');

ALTER TABLE secrets DROP CONSTRAINT secrets_exactly_one_scope_check;
ALTER TABLE secrets ADD CONSTRAINT secrets_exactly_one_scope_check
    CHECK (num_nonnulls(organization_id, user_id, project_id, repository_id) = 1);

DROP INDEX secrets_organization_name_idx;
DROP INDEX secrets_user_name_idx;
DROP INDEX secrets_project_name_idx;
CREATE UNIQUE INDEX secrets_organization_name_idx
    ON secrets (organization_id, COALESCE(environment, ''), name) WHERE organization_id IS NOT NULL;
CREATE UNIQUE INDEX secrets_user_name_idx
    ON secrets (user_id, COALESCE(environment, ''), name) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX secrets_project_name_idx
    ON secrets (project_id, COALESCE(environment, ''), name) WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX secrets_repository_name_idx
    ON secrets (repository_id, COALESCE(environment, ''), name) WHERE repository_id IS NOT NULL;

DROP TRIGGER record_change ON secrets;
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON secrets
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,organization_id,user_id,project_id,repository_id');

-- Which environment a fetch served. Names only, never values.
ALTER TABLE secret_reads ADD COLUMN environment TEXT;
