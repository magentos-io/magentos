-- What attempts are doing while they run, as their runners report it, so that
-- people can watch (docs/adr/0007). An attempt is a task and a lease epoch.
--
-- `attempt_activity` holds one row per attempt, replaced by each report.
-- `attempt_output` holds the redacted output, numbered by the runner so a
-- repeated batch adds nothing, and is deleted after its retention.
--
-- Reported, never proven: nothing decides from these rows. They are not state,
-- change too often for the change log, and have no `record_change` trigger.
-- `text` may hold source code; no column holds a secret on purpose.
CREATE TABLE attempt_activity (
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    lease_epoch BIGINT NOT NULL,
    agent_id UUID NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    phase TEXT NOT NULL
        CONSTRAINT attempt_activity_phase_check CHECK (phase IN
            ('preparing', 'harness', 'checks', 'publishing', 'finished')),
    round INTEGER NOT NULL DEFAULT 0 CHECK (round >= 0),
    input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (input_tokens >= 0),
    output_tokens BIGINT NOT NULL DEFAULT 0 CHECK (output_tokens >= 0),
    output_bytes BIGINT NOT NULL DEFAULT 0 CHECK (output_bytes >= 0),
    truncated BOOLEAN NOT NULL DEFAULT FALSE,
    last_output_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, lease_epoch)
);

CREATE INDEX attempt_activity_updated ON attempt_activity (updated_at);

CREATE TABLE attempt_output (
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    lease_epoch BIGINT NOT NULL,
    seq BIGINT NOT NULL CHECK (seq > 0),
    stream TEXT NOT NULL
        CONSTRAINT attempt_output_stream_check
        CHECK (stream IN ('harness', 'check', 'runner')),
    text TEXT NOT NULL CHECK (octet_length(text) <= 8192),
    at TIMESTAMPTZ NOT NULL,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, lease_epoch, seq)
);

CREATE INDEX attempt_output_received ON attempt_output (received_at);
