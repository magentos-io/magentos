-- A person's preferences are a document kind of their own, kept at the user
-- scope: defaults that make the console and the CLI easier to use, and
-- nothing that grants or limits anything. They are approved when saved,
-- because there is no one to approve one's own preferences.
ALTER TABLE documents DROP CONSTRAINT documents_kind_check;
ALTER TABLE documents ADD CONSTRAINT documents_kind_check
    CHECK (kind IN ('duty_matrix', 'flow', 'limits', 'blueprint', 'feature_brief', 'preferences'));

ALTER TABLE document_proposals DROP CONSTRAINT document_proposals_kind_check;
ALTER TABLE document_proposals ADD CONSTRAINT document_proposals_kind_check
    CHECK (kind IN ('duty_matrix', 'flow', 'limits', 'blueprint', 'feature_brief', 'preferences'));
