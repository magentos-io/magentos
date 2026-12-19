-- The top scope is the tenant, and its `scope_id` is the tenant's id: the
-- `deployment` scope, stored as a missing id or the nil UUID, becomes the
-- default tenant of 0062. The user and agent scopes join the hierarchy.
--
-- A row of the change log keeps the name it was written with; readers still
-- understand `deployment`.

-- Grants, requests, and delegation settings.
ALTER TABLE access_grants DROP CONSTRAINT access_grants_scope_check;
ALTER TABLE access_grants DROP CONSTRAINT access_grants_scope_id_check;
UPDATE access_grants SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE access_grants ALTER COLUMN scope_id SET NOT NULL;
ALTER TABLE access_grants ADD CONSTRAINT access_grants_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository', 'agent', 'user'));

ALTER TABLE access_requests DROP CONSTRAINT access_requests_scope_check;
ALTER TABLE access_requests DROP CONSTRAINT access_requests_scope_id_check;
UPDATE access_requests SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE access_requests ALTER COLUMN scope_id SET NOT NULL;
ALTER TABLE access_requests ADD CONSTRAINT access_requests_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository', 'agent', 'user'));

DROP INDEX delegation_settings_scope_idx;
ALTER TABLE delegation_settings DROP CONSTRAINT delegation_settings_scope_check;
ALTER TABLE delegation_settings DROP CONSTRAINT delegation_settings_scope_id_check;
UPDATE delegation_settings SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE delegation_settings ALTER COLUMN scope_id SET NOT NULL;
ALTER TABLE delegation_settings ADD CONSTRAINT delegation_settings_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository', 'agent', 'user'));
CREATE UNIQUE INDEX delegation_settings_scope_idx ON delegation_settings (scope, scope_id);

-- Kit settings and images.
ALTER TABLE kit_settings DROP CONSTRAINT kit_settings_scope_check;
ALTER TABLE kit_settings DROP CONSTRAINT kit_settings_deployment_check;
UPDATE kit_settings SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE kit_settings ADD CONSTRAINT kit_settings_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository'));

ALTER TABLE kit_images DROP CONSTRAINT kit_images_scope_check;
UPDATE kit_images SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE kit_images ADD CONSTRAINT kit_images_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository'));

-- Versioned documents. A revision refers to its head by scope, so the
-- reference is dropped while both change and put back after.
ALTER TABLE document_revisions
    DROP CONSTRAINT document_revisions_kind_scope_scope_id_name_fkey;
ALTER TABLE documents DROP CONSTRAINT documents_scope_check;
ALTER TABLE documents DROP CONSTRAINT documents_deployment_scope_check;
UPDATE documents SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
UPDATE document_revisions SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE documents ADD CONSTRAINT documents_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository', 'agent', 'user'));
ALTER TABLE document_revisions
    ADD FOREIGN KEY (kind, scope, scope_id, name)
        REFERENCES documents (kind, scope, scope_id, name) ON DELETE CASCADE;

ALTER TABLE document_proposals DROP CONSTRAINT document_proposals_scope_check;
UPDATE document_proposals SET scope = 'tenant', scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE scope = 'deployment';
ALTER TABLE document_proposals ADD CONSTRAINT document_proposals_scope_check
    CHECK (scope IN ('tenant', 'organization', 'project', 'repository', 'agent', 'user'));

-- The flow a run follows, by the scope it came from.
ALTER TABLE flow_runs DROP CONSTRAINT flow_runs_scope_check;
UPDATE flow_runs SET flow_scope = 'tenant', flow_scope_id = '00000000-0000-0000-0000-000000000001'
    WHERE flow_scope = 'deployment';
ALTER TABLE flow_runs ADD CONSTRAINT flow_runs_scope_check
    CHECK (flow_scope IN ('builtin', 'tenant', 'organization', 'project', 'repository', 'agent', 'user'));
