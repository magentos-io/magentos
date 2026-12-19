-- Tenants: the widest scope. A tenant holds organisations, and a user-owned
-- project belongs to its owner's tenant, so every scope chain starts at one.
--
-- Everything that existed before tenants belongs to the default tenant, whose
-- id is fixed so that code and data written for a single deployment keep
-- meaning the same thing; it is also what a new organisation or user gets
-- until a request names another tenant. Nothing here is secret.
CREATE TABLE tenants (
    id UUID PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE CONSTRAINT tenants_slug_check
        CHECK (slug ~ '^[a-z0-9][a-z0-9-]*$'),
    name TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO tenants (id, slug, name)
VALUES ('00000000-0000-0000-0000-000000000001', 'default', 'default');

ALTER TABLE organizations
    ADD COLUMN tenant_id UUID REFERENCES tenants(id);
UPDATE organizations SET tenant_id = '00000000-0000-0000-0000-000000000001';
ALTER TABLE organizations ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE organizations ALTER COLUMN tenant_id SET DEFAULT '00000000-0000-0000-0000-000000000001';
CREATE INDEX organizations_tenant_id_idx ON organizations (tenant_id);

ALTER TABLE users
    ADD COLUMN tenant_id UUID REFERENCES tenants(id);
UPDATE users SET tenant_id = '00000000-0000-0000-0000-000000000001';
ALTER TABLE users ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE users ALTER COLUMN tenant_id SET DEFAULT '00000000-0000-0000-0000-000000000001';
CREATE INDEX users_tenant_id_idx ON users (tenant_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON tenants
    FOR EACH ROW EXECUTE FUNCTION record_change('id');
