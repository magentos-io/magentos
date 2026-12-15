-- Guardrails: rules the control plane enforces on what agents may do (see
-- `magentos_contracts::guardrails`).
--
-- `guardrail_sets` keeps every version of the guardrails of one scope, an
-- organisation, a project, or a repository: a document of condition trees and
-- effects. Enforcement reads the latest of each scope that applies, and a
-- decision names the version it was made under. Setting the same document
-- again adds no version. `scope_id` has no foreign key, because it points at
-- one of three tables; the storage code checks that the scope exists. No
-- column is secret.
CREATE TABLE guardrail_sets (
    scope TEXT NOT NULL CONSTRAINT guardrail_sets_scope_check
        CHECK (scope IN ('organization', 'project', 'repository')),
    scope_id UUID NOT NULL,
    version INTEGER NOT NULL CONSTRAINT guardrail_sets_version_check CHECK (version > 0),
    document JSONB NOT NULL
        CONSTRAINT guardrail_sets_document_check CHECK (jsonb_typeof(document) = 'object'),
    defined_by UUID,
    defined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (scope, scope_id, version)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON guardrail_sets
    FOR EACH ROW EXECUTE FUNCTION record_change('scope,scope_id,version', 'scope_id');
