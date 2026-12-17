# One parcel per task, one channel each way

The runner fetches what a task needs with separate calls: secrets (a failure
releases the task), skills (a failure only warns), the kit profile. Guardrails
never reach it. Each outbound call handles the lease epoch, retries,
idempotency, and redaction on its own.

## Decision

The API assembles a **parcel** for a task under its lease: typed parts
(environment, secrets, skills, guardrail brief, kit), each with a version, a
cache rule, and whether the task needs it. The runner's **Postman** receives it
in one call and sends everything outbound through one path that stamps the
lease, keeps idempotency keys across retries, and redacts. A new deliverable is
a new part, not a new route and client call.

Cacheable parts travel as deltas over manifests of keyed digests, checked
against a root hash. Secrets are never cached and never delta'd.

## Alternatives rejected

- **Put the parcel in the claim response**: claims are replayed and logged.
- **One outbound endpoint**: the routes differ in capability and idempotency
  scope, which stay as they are.

## Consequences

`GET /v1/tasks/{id}/secrets` and `/skills` remain as aliases for older runners.
