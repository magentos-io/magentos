# Live attempt data travels over SSE and POST

Runners stay outbound-only. What an attempt is doing goes from the runner to
the API in HTTP POST batches; what the server has to say, to runners and to
viewers, goes over server-sent events. This reuses the authentication,
reconnection, and PostgreSQL `LISTEN/NOTIFY` fan-out the change log stream
already has, so any API replica can serve any stream. WebSockets and gRPC
would each add a second transport for no need we have; NATS stays between
services.

Everything a runner sends here is reported, never proven (ADR 0004): it is
shown to people and decides nothing.

Two rules of the project do not apply to this data:

- `attempt_activity` and `attempt_output` have no `record_change` trigger.
  Transactions that write the change log commit one at a time, which cannot
  carry output at the rate a harness produces it, and the rows are not state:
  they are a short-lived copy of what happened on a host.
- A report carries no idempotency key. Its lines are numbered by the runner
  and stored once per (task, lease epoch, number), so a repeat adds nothing,
  without a stored outcome per batch.
