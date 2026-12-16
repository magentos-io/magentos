-- Role bindings (docs/AUTHORIZATION.md): a person, or a group and the people
-- in it and in its subgroups, holds a role on an organization or a project.
-- A role held on an organization covers its projects.
--
-- The roles are the predefined ones of `magentos_contracts::PredefinedRole`;
-- what each role allows is in the code, not here. Grants every caller holds
-- without a binding are not stored either: what everyone may read, the
-- deployment's administrators (named by the identity service), and the owner
-- of a project (`projects.user_id`), who holds `owner` on it.
--
-- A binding is an annotation of its subject and its scope: deleting either
-- deletes it. No column is secret.
CREATE TABLE role_bindings (
    id UUID PRIMARY KEY,
    user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    group_id UUID REFERENCES groups(id) ON DELETE CASCADE,
    role TEXT NOT NULL
        CONSTRAINT role_bindings_role_check
        CHECK (role IN ('viewer', 'member', 'admin', 'owner')),
    organization_id UUID REFERENCES organizations(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT role_bindings_one_subject_check
        CHECK ((user_id IS NULL) <> (group_id IS NULL)),
    CONSTRAINT role_bindings_one_scope_check
        CHECK ((organization_id IS NULL) <> (project_id IS NULL))
);

-- A subject holds a role on a scope once.
CREATE UNIQUE INDEX role_bindings_unique ON role_bindings
    (COALESCE(user_id, group_id), role, COALESCE(organization_id, project_id));
CREATE INDEX role_bindings_user ON role_bindings (user_id) WHERE user_id IS NOT NULL;
CREATE INDEX role_bindings_group ON role_bindings (group_id) WHERE group_id IS NOT NULL;
CREATE INDEX role_bindings_organization ON role_bindings (organization_id)
    WHERE organization_id IS NOT NULL;
CREATE INDEX role_bindings_project ON role_bindings (project_id) WHERE project_id IS NOT NULL;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON role_bindings
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,user_id,group_id,organization_id,project_id');
