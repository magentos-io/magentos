-- What each runner host's slots are doing, as its runner last reported:
-- which agent works on which task, until when it expects to be busy, the
-- capacity no running task holds, and the repositories it has a copy of.
--
-- One row per host, replaced every 30 seconds. A report older than three of
-- those counts as absent. Runners are untrusted, so placement takes
-- `busy_until` as a hint only: it estimates when a slot frees from what the
-- server observed, and uses a report only to bring that time earlier.
--
-- No column is secret. `reported_at` moves at each report and is left out of
-- the change log, so a report that changes nothing logs nothing.
CREATE TABLE runner_host_availability (
    host_id UUID PRIMARY KEY REFERENCES runner_hosts(id) ON DELETE CASCADE,
    report JSONB NOT NULL
        CONSTRAINT runner_host_availability_report_check
        CHECK (jsonb_typeof(report) = 'object'),
    reported_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON runner_host_availability
    FOR EACH ROW EXECUTE FUNCTION record_change('host_id', 'host_id', 'reported_at');
