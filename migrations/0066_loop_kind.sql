-- A loop, what one attempt does, is a document kind of its own.
ALTER TABLE documents DROP CONSTRAINT documents_kind_check;
ALTER TABLE documents ADD CONSTRAINT documents_kind_check
    CHECK (kind IN ('duty_matrix', 'flow', 'loop', 'limits', 'blueprint', 'feature_brief', 'preferences'));

ALTER TABLE document_proposals DROP CONSTRAINT document_proposals_kind_check;
ALTER TABLE document_proposals ADD CONSTRAINT document_proposals_kind_check
    CHECK (kind IN ('duty_matrix', 'flow', 'loop', 'limits', 'blueprint', 'feature_brief', 'preferences'));
