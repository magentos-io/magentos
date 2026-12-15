-- Skills: named instructions (a `SKILL.md`) that an organisation keeps and
-- that agents receive when they work (see `magentos_contracts::skills`).
--
-- `skills` belongs to an organisation. A skill starts as a draft, written by
-- hand or imported from a Git repository (`source` pins the repository, the
-- path, and the commit), and the runner receives approved skills only: a
-- change of body makes it a draft again. Skills hold no secret by design, and
-- the scan before approval blocks text that looks like one, so no column is
-- hidden from the change log.
--
-- `skill_assignments` says what a skill applies to: a project, a repository,
-- or an agent. `scope_id` has no foreign key, because it points at one of
-- three tables; the storage code checks that it exists, and the resolution
-- ignores an assignment whose target is gone.
CREATE TABLE skills (
    id UUID PRIMARY KEY,
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    name TEXT NOT NULL CONSTRAINT skills_name_check
        CHECK (name ~ '^[a-z](-?[a-z0-9])*$' AND char_length(name) <= 64),
    description TEXT NOT NULL,
    body TEXT NOT NULL CONSTRAINT skills_body_check CHECK (octet_length(body) <= 65536),
    version INTEGER NOT NULL DEFAULT 1 CONSTRAINT skills_version_check CHECK (version > 0),
    content_hash TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'draft' CONSTRAINT skills_status_check
        CHECK (status IN ('draft', 'approved')),
    source JSONB CONSTRAINT skills_source_check CHECK (source IS NULL OR jsonb_typeof(source) = 'object'),
    approved_by UUID,
    created_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT skills_name_unique UNIQUE (organization_id, name)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON skills
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,organization_id');

CREATE TABLE skill_assignments (
    skill_id UUID NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    scope TEXT NOT NULL CONSTRAINT skill_assignments_scope_check
        CHECK (scope IN ('project', 'repository', 'agent')),
    scope_id UUID NOT NULL,
    assigned_by UUID,
    assigned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (skill_id, scope, scope_id)
);

CREATE INDEX skill_assignments_scope_idx ON skill_assignments (scope, scope_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON skill_assignments
    FOR EACH ROW EXECUTE FUNCTION record_change('skill_id,scope,scope_id', 'skill_id,scope_id');
