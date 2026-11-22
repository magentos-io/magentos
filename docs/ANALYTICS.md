# Analytics

`magentos-analytics` turns what happens in Magentos into metrics, cut by
dimensions over time, and into estimates. Dashboards, cost tracking, alerts,
exports, and runner placement all ask it. It is a service of its own, like the
identity service: it owns its database, `magentos_analytics`, learns
everything from events, and never reads another service's database. Every
other service works without it ([ADR 0001](adr/0001-analytics-is-a-separate-service.md)).

## Principles

- **One input, the CloudEvent.** The control plane's events arrive from NATS;
  later sources (runner reports, OTLP) are turned into the same envelope at
  the edge ([ADR 0002](adr/0002-every-source-becomes-a-cloudevent.md)).
- **Raw events are kept**, and facts are projections of them, so a new or
  changed projection is rebuilt from history.
- **Trust is explicit.** A fact the control plane witnessed is `observed`; one
  a runner reports is `reported`, and decisions never rest on it
  ([ADR 0004](adr/0004-placement-trusts-only-observed-facts.md)).
- **Freshness is explicit.** Answers say how current they are (`as_of`,
  `lag_seconds`).
- **PostgreSQL, behind traits**, so a columnar store can replace it later
  ([ADR 0003](adr/0003-analytics-on-postgresql-behind-traits.md)).

## Running it

`docker compose up analytics` starts it on port 8086, with its database
created on first start. The API forwards `/analytics` to it.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | The analytics database, created when missing |
| `MAGENTOS_IDENTITY_URL` | required | The identity service, whose tokens callers present |
| `MAGENTOS_IDENTITY_ISSUER` | `<identity URL>/identity` | The `iss` of those tokens |
| `MAGENTOS_ANALYTICS_BIND_ADDRESS` | `0.0.0.0:8086` | Where the HTTP server listens |
| `MAGENTOS_NATS_URL` | unset | The control plane's bus; unset, nothing is ingested |
| `MAGENTOS_EVENT_STREAM` | `MAGENTOS_EVENTS` | Its JetStream stream |
| `MAGENTOS_EVENT_CONSUMER` | `magentos-analytics` | Durable consumer name, shared by the replicas |

## Ingestion

Every event takes one path, whatever its source
(`magentos_analytics::Pipeline`):

1. **Normalize** payloads recorded before their contract was typed, and lift
   old versions of a type to the current one (`contract::Upcaster`).
2. **Check** the event against its contract: the `io.magentos` namespace, and
   for typed events the payload published in [docs/events](events/README.md).
3. **Record it once** in `raw_events`, keyed by its CloudEvents `source` and
   `id`, so a redelivery, or the same event read from the bus and from the
   history, changes nothing.
4. **Project** it, in the same transaction, into the facts of every
   projection that reads its type.

An event its contract or a projection refuses is kept in `dead_events` with
the reason, and acknowledged: it would fail again. Only a database failure
makes the bus deliver it again.

### Sources

- **The bus**, live: a durable JetStream consumer of `io.magentos.>`, from the
  start of the stream on its first run. Only services publish there, so its
  facts are `observed`.
- **The history**, once: the bus keeps 30 days of events, so a deployment that
  starts analytics later reads the rest from the control plane:

  ```bash
  MAGENTOS_API_URL=http://api:8080/ MAGENTOS_TOKEN=<operator token> \
    magentos-analytics backfill
  ```

  The token must read the history (`io.magentos.events.export`); it travels in
  the environment and the service keeps no copy. The backfill resumes where it
  stopped, and overlaps safely with the bus.

## Who reads what

Callers present the identity service's access tokens, or a credential it
exchanges. The operator and administrators read every project; an agent reads
its own project; other people read nothing until organisation roles say which
projects are theirs.

| Route | Answer |
|---|---|
| `GET /analytics/healthz` | `204` while the process runs |
| `GET /analytics/readyz` | `204` while the database answers |
| `GET /analytics/v1/freshness` | `as_of` and `lag_seconds` of the newest event applied |

## Database

Two kinds of tables live in `magentos_analytics`
(`migrations/analytics/`):

- state people change, such as metric definitions, with the `record_change`
  trigger and the change log, as in the other services;
- derived data (raw events, facts, rollups, projection positions), rebuilt
  from events and written by the pipeline only, without the trigger.

Writes open with `magentos_analytics::db::begin_change`. Tests take
`#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]`.
