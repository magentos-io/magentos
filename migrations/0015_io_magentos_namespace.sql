-- Every Magentos identifier lives in the `io.magentos` namespace: event types
-- are `io.magentos.<aggregate>.<event>.v<n>`, outbox destinations are
-- `io.magentos.<consumer>`, and resource names are
-- `mrn:io.magentos:<resource>:<uuid>`. Rows written before this migration are
-- renamed so that consumers match a single spelling, and constraints keep new
-- rows inside the namespace.

UPDATE events SET event_type = 'io.' || event_type
WHERE event_type LIKE 'magentos.%';

-- Event payloads and replayable responses embed resource names. Rewrite them
-- so that neither a consumer nor a replayed request sees the old spelling.
UPDATE events
SET payload = replace(payload::text, '"mrn:magentos:', '"mrn:io.magentos:')::jsonb
WHERE payload::text LIKE '%"mrn:magentos:%';

UPDATE idempotency_keys
SET response_body = replace(response_body::text, '"mrn:magentos:', '"mrn:io.magentos:')::jsonb
WHERE response_body::text LIKE '%"mrn:magentos:%';

ALTER TABLE events ADD CONSTRAINT events_event_type_namespace_check
    CHECK (event_type LIKE 'io.magentos.%');

UPDATE outbox SET destination = 'io.magentos.' || destination
WHERE destination NOT LIKE 'io.magentos.%';

-- Storage names the destination of every row it queues.
ALTER TABLE outbox ALTER COLUMN destination DROP DEFAULT;
ALTER TABLE outbox ADD CONSTRAINT outbox_destination_namespace_check
    CHECK (destination LIKE 'io.magentos.%');
