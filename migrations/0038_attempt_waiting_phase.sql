-- An attempt may wait for a person: its agent asked a question and the
-- runner keeps the harness open a while for the reply (docs/RUNNER.md,
-- "Questions").
ALTER TABLE attempt_activity DROP CONSTRAINT attempt_activity_phase_check;
ALTER TABLE attempt_activity ADD CONSTRAINT attempt_activity_phase_check CHECK (phase IN
    ('preparing', 'harness', 'waiting', 'checks', 'publishing', 'finished'));
