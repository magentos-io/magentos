CREATE TABLE organizations (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE projects
    ADD COLUMN organization_id UUID REFERENCES organizations(id),
    ADD COLUMN user_id UUID REFERENCES users(id);

ALTER TABLE projects
    ADD CONSTRAINT projects_exactly_one_owner_check
    CHECK ((organization_id IS NULL) <> (user_id IS NULL)) NOT VALID;

CREATE INDEX projects_organization_id_idx ON projects (organization_id)
    WHERE organization_id IS NOT NULL;
CREATE INDEX projects_user_id_idx ON projects (user_id)
    WHERE user_id IS NOT NULL;
