-- Instructions: named blocks of the system prompt that an organisation keeps
-- and that the agent always receives, at the head of its prompt (see
-- `magentos_contracts::instructions`).
--
-- Same cycle as skills (draft, scan, approval of a hash). The name is not
-- unique in the organisation: a block of the same name assigned lower down
-- replaces the one above it. It never changes, and each assignment copies it,
-- so that the database holds one block per name at each node. Nothing secret:
-- no column is hidden from the change log.
CREATE TABLE instructions (
    id UUID PRIMARY KEY,
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    name TEXT NOT NULL CONSTRAINT instructions_name_check
        CHECK (name ~ '^[a-z](-?[a-z0-9])*$' AND char_length(name) <= 64),
    description TEXT NOT NULL CONSTRAINT instructions_description_check
        CHECK (char_length(description) <= 1024),
    body TEXT NOT NULL CONSTRAINT instructions_body_check
        CHECK (octet_length(body) BETWEEN 1 AND 16384),
    version INTEGER NOT NULL DEFAULT 1 CONSTRAINT instructions_version_check CHECK (version > 0),
    content_hash TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'draft' CONSTRAINT instructions_status_check
        CHECK (status IN ('draft', 'approved')),
    approved_by UUID,
    created_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT instructions_id_name_unique UNIQUE (id, name)
);

CREATE INDEX instructions_organization_name_idx ON instructions (organization_id, name);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON instructions
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,organization_id');

-- `scope_id` has no foreign key, because it points at one of four tables: the
-- storage code checks the target, and the resolution ignores an assignment
-- whose target is gone. Only the organisation's assignment may be locked; the
-- storage code refuses, under an advisory lock per name, a lower assignment of
-- a locked name and a lock over existing lower ones.
CREATE TABLE instruction_assignments (
    instruction_id UUID NOT NULL,
    name TEXT NOT NULL,
    scope TEXT NOT NULL CONSTRAINT instruction_assignments_scope_check
        CHECK (scope IN ('organization', 'project', 'repository', 'agent')),
    scope_id UUID NOT NULL,
    locked BOOLEAN NOT NULL DEFAULT false,
    assigned_by UUID,
    assigned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (instruction_id, scope, scope_id),
    CONSTRAINT instruction_assignments_instruction_fkey FOREIGN KEY (instruction_id, name)
        REFERENCES instructions (id, name) ON DELETE CASCADE,
    CONSTRAINT instruction_assignments_lock_check CHECK (NOT locked OR scope = 'organization'),
    CONSTRAINT instruction_assignments_one_per_name UNIQUE (scope, scope_id, name)
);

CREATE INDEX instruction_assignments_scope_idx ON instruction_assignments (scope, scope_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON instruction_assignments
    FOR EACH ROW EXECUTE FUNCTION record_change('instruction_id,scope,scope_id', 'instruction_id,scope_id');
