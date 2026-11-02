# API Conventions

The canonical API is versioned under `/v1`. CLI, MCP, and the Web UI must use these domain operations rather than duplicating business rules.

For connection ownership, credential encryption, provider setup, operational
security, and CLI/API examples, see [Connections](CONNECTIONS.md).

The CLI keeps API versions out of its command syntax. Use `--api-version v1`
(or `MAGENTOS_API_VERSION=v1`) to choose an endpoint version:

```bash
magentos --api-version v1 projects create --name example
```

## Health

```bash
curl -i http://127.0.0.1:8080/healthz
curl -i http://127.0.0.1:8080/readyz
```

`/healthz` reports process liveness. `/readyz` also verifies PostgreSQL connectivity.

## Foundation endpoints

| Method | Endpoint | Purpose |
|---|---|---|
| `POST` | `/v1/organizations` | Create an organization principal |
| `POST` | `/v1/users` | Create a user principal |
| `POST` | `/v1/projects` | Create a project |
| `POST` | `/v1/repositories` | Register a Git repository |
| `POST` | `/v1/connections` | Register a provider or generic Git connection |
| `POST` | `/v1/tasks` | Create a ready task from a fixed Git object ID |
| `POST` | `/v1/tasks/{task_id}/claim` | Acquire or replay a task lease |

`base_sha` must be a 40-character SHA-1 or 64-character SHA-256 hexadecimal Git object ID.

## Resource ownership and connections

Organizations and users are top-level principals. Every project has exactly one
owner specified as an organization or user, and every repository belongs to one
project. Responses include a canonical URI-style Magentos Resource Name (MRN),
for example `mrn:magentos:organization:{uuid}`.

Connections are owned by a user, organization, or project. GitHub and GitLab
accept OAuth or personal access token connections; generic Git accepts public,
HTTPS-token, or SSH-key connections. Credential material is accepted only when
creating the connection and is encrypted before persistence. It is never
returned by the API.

Create a token-backed GitHub connection:

```bash
printf '%s' "$GITHUB_TOKEN" | magentos connections create \
  --name engineering-github \
  --owner-type organization \
  --owner-id "$organization_id" \
  --provider github \
  --auth-method personal-access-token \
  --credential-stdin
```

## Idempotent task claims

Every claim requires an `Idempotency-Key` header. Magentos stores successful claim responses for 24 hours.

- Repeating the same task, agent, lease duration, and key returns the original lease response.
- Reusing a key with different claim input returns `409 IDEMPOTENCY_KEY_REUSED`.
- A different agent cannot claim a task with an unexpired lease.

```bash
curl -sS -X POST "http://127.0.0.1:8080/v1/tasks/$task_id/claim" \
  -H 'content-type: application/json' \
  -H 'Idempotency-Key: claim-login-001' \
  --data '{
    "agent_id": "00000000-0000-4000-8000-000000000001",
    "requested_lease_seconds": 120
  }'
```

## Error envelope

All current API failures return JSON in this shape:

```json
{
  "code": "CONFLICT",
  "message": "task already has an active lease",
  "retryable": false
}
```

Error codes are machine-readable. Clients must use the code and HTTP status for control flow, not the human-readable message.
