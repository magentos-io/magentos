-- Why an attempt got its loop: what the selection looked at and said.
ALTER TABLE attempt_loops ADD COLUMN reasons JSONB NOT NULL DEFAULT '[]'
    CONSTRAINT attempt_loops_reasons_check CHECK (jsonb_typeof(reasons) = 'array');
