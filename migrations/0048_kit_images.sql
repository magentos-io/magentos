-- Kit images: Dockerfiles the control plane rendered from a kit, and the runs
-- that built them (see `magentos_domain::image`).
--
-- The control plane renders the Dockerfile and keeps its hash; a runner that
-- builds reports the hash of what it built, and only a match is `verified`.
-- No column is secret.
CREATE TABLE kit_images (
    id UUID PRIMARY KEY,
    scope TEXT NOT NULL CONSTRAINT kit_images_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID NOT NULL,
    pack_id TEXT NOT NULL,
    pack_version TEXT NOT NULL,
    dockerfile TEXT NOT NULL,
    dockerfile_sha256 TEXT NOT NULL,
    base TEXT NOT NULL,
    baked JSONB NOT NULL DEFAULT '[]'
        CONSTRAINT kit_images_baked_check CHECK (jsonb_typeof(baked) = 'array'),
    status TEXT NOT NULL DEFAULT 'requested' CONSTRAINT kit_images_status_check
        CHECK (status IN ('requested', 'building', 'built', 'verified', 'rejected', 'failed')),
    requested_by UUID,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    built_by UUID,
    image_ref TEXT,
    digest TEXT,
    reason TEXT,
    verified_at TIMESTAMPTZ
);

CREATE INDEX kit_images_open_idx ON kit_images (requested_at) WHERE status = 'requested';
CREATE INDEX kit_images_scope_idx ON kit_images (scope, scope_id, pack_id, requested_at DESC);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON kit_images
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'scope_id,built_by');
