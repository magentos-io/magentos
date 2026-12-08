-- Messages people send to the agent working on an attempt. The runner is told
-- of them over its signal stream, passes the text to the model, and says so in
-- its next report, which sets `delivered_at`. A message of an attempt that
-- ended first stays undelivered. `body` is what a person wrote to the model
-- and is not secret; nobody should put a credential in it.
CREATE TABLE attempt_messages (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    lease_epoch BIGINT NOT NULL,
    author_id UUID REFERENCES users(id),
    body TEXT NOT NULL
        CONSTRAINT attempt_messages_body_check CHECK (char_length(body) BETWEEN 1 AND 4000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at TIMESTAMPTZ
);

CREATE INDEX attempt_messages_task ON attempt_messages (task_id, lease_epoch, created_at);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON attempt_messages
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,task_id');
