-- Custom roles and roles on one agent (docs/AUTHORIZATION.md).
--
-- A custom role is a named set of the permissions people can be given
-- (`magentos_contracts::USER_PERMISSIONS`), defined for the whole deployment.
-- Its permissions are stored by name; one the code no longer knows allows
-- nothing. Changing them changes what every binding of the role allows.
--
-- A role binding now gives a predefined role (`role`) or a custom one
-- (`custom_role_id`), on an organization, a project, or an agent someone
-- registered (`agent_id`): an owner shares their agent and its work that way.
-- A custom role still bound cannot be deleted.
--
-- No column is secret.
CREATE TABLE roles (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL
        CONSTRAINT roles_name_check
        CHECK (name ~ '^[a-z0-9_-]{1,64}$' AND name NOT IN ('viewer', 'member', 'admin', 'owner')),
    description TEXT NOT NULL DEFAULT '',
    permissions TEXT[] NOT NULL
        CONSTRAINT roles_permissions_check CHECK (cardinality(permissions) > 0),
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT roles_name_unique UNIQUE (name)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON roles
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id');

ALTER TABLE role_bindings
    ALTER COLUMN role DROP NOT NULL,
    ADD COLUMN custom_role_id UUID REFERENCES roles(id),
    ADD COLUMN agent_id UUID REFERENCES agents(id) ON DELETE CASCADE,
    ADD CONSTRAINT role_bindings_one_role_check
        CHECK ((role IS NULL) <> (custom_role_id IS NULL)),
    DROP CONSTRAINT role_bindings_one_scope_check,
    ADD CONSTRAINT role_bindings_one_scope_check
        CHECK (num_nonnulls(organization_id, project_id, agent_id) = 1);

DROP INDEX role_bindings_unique;
CREATE UNIQUE INDEX role_bindings_unique ON role_bindings (
    COALESCE(user_id, group_id),
    COALESCE(role, custom_role_id::TEXT),
    COALESCE(organization_id, project_id, agent_id)
);
CREATE INDEX role_bindings_agent ON role_bindings (agent_id) WHERE agent_id IS NOT NULL;
CREATE INDEX role_bindings_custom_role ON role_bindings (custom_role_id)
    WHERE custom_role_id IS NOT NULL;

DROP TRIGGER record_change ON role_bindings;
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON role_bindings
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,user_id,group_id,organization_id,project_id,agent_id,custom_role_id');
