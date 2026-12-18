-- Versioned documents: one mechanism for the settings people edit at runtime
-- (see `magentos_contracts::versioning` and ADR 0021): the duty matrix, flows,
-- limits, blueprints, and feature briefs.
--
-- `documents` holds the head of each document: its kind, scope, and name, the
-- number of its latest revision, and the document itself. A trigger writes
-- every head change into `document_revisions` in the same transaction, as
-- `snapshot_environment` does for environments (0053), so no write path can
-- skip the history. A rollback is a new revision that copies an old one.
-- `document_proposals` holds revisions that agents or people propose and that
-- a person with `io.magentos.document.manage` accepts or rejects.
--
-- `scope_id` has no foreign key, because it points at one of three tables
-- (the nil UUID is the deployment); the storage code checks that the scope
-- exists. No column is secret: documents hold rules and settings, never
-- values from the vault.
CREATE TABLE documents (
    kind TEXT NOT NULL CONSTRAINT documents_kind_check
        CHECK (kind IN ('duty_matrix', 'flow', 'limits', 'blueprint', 'feature_brief')),
    scope TEXT NOT NULL CONSTRAINT documents_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID NOT NULL,
    name TEXT NOT NULL CONSTRAINT documents_name_check
        CHECK (name ~ '^[a-z0-9][a-z0-9._-]{0,63}$'),
    revision BIGINT NOT NULL CONSTRAINT documents_revision_check CHECK (revision > 0),
    document JSONB NOT NULL
        CONSTRAINT documents_document_check CHECK (jsonb_typeof(document) = 'object'),
    content_hash TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'draft' CONSTRAINT documents_status_check
        CHECK (status IN ('draft', 'approved')),
    enforced BOOLEAN NOT NULL DEFAULT false,
    updated_by UUID,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (kind, scope, scope_id, name),
    CONSTRAINT documents_deployment_scope_check
        CHECK ((scope = 'deployment') = (scope_id = '00000000-0000-0000-0000-000000000000')),
    CONSTRAINT documents_enforced_kind_check
        CHECK (NOT enforced OR kind <> 'feature_brief')
);

CREATE TABLE document_revisions (
    kind TEXT NOT NULL,
    scope TEXT NOT NULL,
    scope_id UUID NOT NULL,
    name TEXT NOT NULL,
    revision BIGINT NOT NULL CONSTRAINT document_revisions_revision_check CHECK (revision > 0),
    document JSONB NOT NULL,
    content_hash TEXT NOT NULL,
    status TEXT NOT NULL CONSTRAINT document_revisions_status_check
        CHECK (status IN ('draft', 'approved')),
    enforced BOOLEAN NOT NULL DEFAULT false,
    author UUID,
    reason TEXT CONSTRAINT document_revisions_reason_check CHECK (char_length(reason) <= 500),
    restored_from BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (kind, scope, scope_id, name, revision),
    FOREIGN KEY (kind, scope, scope_id, name)
        REFERENCES documents (kind, scope, scope_id, name) ON DELETE CASCADE
);

-- The reason and the revision a rollback restores are not columns of the head:
-- the storage code sets them for the next head change through transaction-local
-- settings, so the trigger can record them with the revision it writes.
CREATE FUNCTION snapshot_document() RETURNS trigger AS $$
DECLARE
    note TEXT := NULLIF(current_setting('magentos.document_reason', true), '');
    restored BIGINT := NULLIF(current_setting('magentos.document_restored_from', true), '')::BIGINT;
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.revision = OLD.revision THEN
        -- Approving or sending back a revision changes its status in place.
        IF NEW.status <> OLD.status OR NEW.enforced <> OLD.enforced THEN
            UPDATE document_revisions
               SET status = NEW.status, enforced = NEW.enforced
             WHERE kind = NEW.kind AND scope = NEW.scope AND scope_id = NEW.scope_id
               AND name = NEW.name AND revision = NEW.revision;
        END IF;
        RETURN NEW;
    END IF;
    INSERT INTO document_revisions
        (kind, scope, scope_id, name, revision, document, content_hash, status,
         enforced, author, reason, restored_from)
    VALUES
        (NEW.kind, NEW.scope, NEW.scope_id, NEW.name, NEW.revision, NEW.document,
         NEW.content_hash, NEW.status, NEW.enforced, NEW.updated_by, note, restored);
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER snapshot AFTER INSERT OR UPDATE ON documents
    FOR EACH ROW EXECUTE FUNCTION snapshot_document();

-- A revision is history: it is never rewritten, except for the status the
-- trigger above keeps in step with the head.
CREATE FUNCTION reject_revision_rewrite() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    IF NEW.document IS DISTINCT FROM OLD.document
       OR NEW.content_hash IS DISTINCT FROM OLD.content_hash
       OR NEW.revision IS DISTINCT FROM OLD.revision
       OR NEW.author IS DISTINCT FROM OLD.author
       OR NEW.reason IS DISTINCT FROM OLD.reason THEN
        RAISE EXCEPTION 'a document revision cannot be rewritten';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER reject_rewrite BEFORE UPDATE ON document_revisions
    FOR EACH ROW EXECUTE FUNCTION reject_revision_rewrite();

CREATE TABLE document_proposals (
    id UUID PRIMARY KEY,
    kind TEXT NOT NULL CONSTRAINT document_proposals_kind_check
        CHECK (kind IN ('duty_matrix', 'flow', 'limits', 'blueprint', 'feature_brief')),
    scope TEXT NOT NULL CONSTRAINT document_proposals_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID NOT NULL,
    name TEXT NOT NULL CONSTRAINT document_proposals_name_check
        CHECK (name ~ '^[a-z0-9][a-z0-9._-]{0,63}$'),
    base_revision BIGINT NOT NULL CONSTRAINT document_proposals_base_check CHECK (base_revision >= 0),
    document JSONB NOT NULL
        CONSTRAINT document_proposals_document_check CHECK (jsonb_typeof(document) = 'object'),
    reason TEXT CONSTRAINT document_proposals_reason_check CHECK (char_length(reason) <= 500),
    proposed_by UUID,
    status TEXT NOT NULL DEFAULT 'open' CONSTRAINT document_proposals_status_check
        CHECK (status IN ('open', 'accepted', 'rejected')),
    accepted_revision BIGINT,
    decided_by UUID,
    decided_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT document_proposals_accepted_check
        CHECK ((status = 'accepted') = (accepted_revision IS NOT NULL))
);
CREATE INDEX document_proposals_open_idx
    ON document_proposals (kind, scope, scope_id, name) WHERE status = 'open';

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON documents
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'kind,scope,scope_id,name', 'scope_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON document_revisions
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'kind,scope,scope_id,name,revision', 'scope_id', 'document');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON document_proposals
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,scope_id', 'document');
