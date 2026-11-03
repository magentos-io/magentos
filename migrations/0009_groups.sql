-- Groups organize users inside one organization and may nest. The parent is
-- fixed at creation, so the hierarchy cannot form a cycle, and the composite
-- key keeps every group in its parent's organization.
CREATE TABLE groups (
    id UUID PRIMARY KEY,
    organization_id UUID NOT NULL REFERENCES organizations(id),
    parent_group_id UUID,
    name TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE NULLS NOT DISTINCT (organization_id, parent_group_id, name),
    FOREIGN KEY (organization_id, parent_group_id) REFERENCES groups(organization_id, id)
);

CREATE INDEX groups_parent_group_id_idx ON groups (parent_group_id)
    WHERE parent_group_id IS NOT NULL;

-- Memberships are annotations of a user, so they never block deleting one.
CREATE TABLE group_members (
    group_id UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (group_id, user_id)
);

CREATE INDEX group_members_user_id_idx ON group_members (user_id);
