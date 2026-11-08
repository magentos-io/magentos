# API Conventions

The canonical API is versioned under `/v1`. CLI, MCP, and the Web UI must use these domain operations rather than duplicating business rules.

For connection ownership, credential encryption, provider setup, operational
security, and CLI/API examples, see [Connections](CONNECTIONS.md).

The CLI keeps API versions out of its command syntax. Use `--api-version v1`
(or `MAGENTOS_API_VERSION=v1`) to choose an endpoint version:

```bash
magentos --api-version v1 projects create --name example \
  --owner-type organization --owner-id "$organization_id"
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
| `PUT` | `/v1/repositories/{repository_id}/connection` | Point a repository at another connection, or detach it |
| `POST` | `/v1/connections` | Register a provider or generic Git connection |
| `POST` | `/v1/connections/oauth/authorize` | Begin a PKCE OAuth authorization |
| `POST` | `/v1/connections/oauth/complete` | Exchange a localhost-captured OAuth code |
| `POST` | `/v1/tasks` | Create a ready task from a fixed Git object ID |
| `GET` | `/v1/tasks` | List tasks, optionally filtered by repository and state |
| `GET` | `/v1/tasks/{task_id}` | Read a task with its owner, repository, Git connection, and lease |
| `POST` | `/v1/tasks/{task_id}/claim` | Acquire or replay a task lease |
| `POST` | `/v1/tasks/{task_id}/renew` | Extend a lease the caller holds |
| `POST` | `/v1/tasks/{task_id}/release` | Give a claimed task back |
| `POST` | `/v1/tasks/{task_id}/changes` | Publish the result of a leased task as a change, after the Git host confirms it |
| `GET` | `/v1/changes/{change_id}` | Read a proposed change |
| `DELETE` | `/v1/{resource}/{id}` | Delete one organization, user, project, repository, connection, task, or group |
| `GET` | `/v1/tree/{resource}/{id}` | Return the typed ownership-context tree |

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

### Changing a repository's connection

`PUT /v1/repositories/{repository_id}/connection` replaces the connection a
repository uses for Git access, for example to swap an over-broad token for a
narrower one without recreating the repository and losing its tasks and
changes. It requires an `Idempotency-Key`.

```json
{ "connection_id": "..." }
```

`connection_id` is required; `null` detaches the repository from any
connection. The rule that applies at creation applies here too: the connection
must be owned by the repository's project or by that project's direct owner,
or the request fails with `409 CONFLICT`. An unknown repository or connection
is `404 NOT_FOUND`, and a missing or unknown field is `400 VALIDATION_FAILED`.
The response is the updated repository.

The change log records the old and the new connection, and the event
`magentos.repository.connection_changed.v1` carries `previous_connection_id`.
Changes already proposed keep the verification they had; the next call to the
Git host uses the new connection. This is an operator action: once
authentication exists, agent tokens cannot call it.

```bash
magentos repositories set-connection --repository-id "$REPOSITORY_ID" \
  --connection-id "$CONNECTION_ID"
magentos repositories set-connection --repository-id "$REPOSITORY_ID" --detach
```

## Groups

A group belongs to one organization and may nest under a parent in the same organization. The parent is set at creation and cannot change, so the hierarchy cannot contain a cycle. Names are unique among siblings; a duplicate returns `409 CONFLICT`.

| Method and path | Purpose |
| --- | --- |
| `POST /v1/groups` | Create a group with `organization_id`, `name`, and optional `parent_group_id` |
| `GET /v1/groups` | List groups, filtered by `organization_id`, `parent_group_id`, or direct member `user_id` |
| `GET /v1/groups/{group_id}` | Read one group |
| `DELETE /v1/groups/{group_id}` | Delete a group; `?force=true` is required when it has nested groups or members, and removes them |
| `GET /v1/groups/{group_id}/members` | List members; `?include_descendants=true` adds the members of nested groups, each user once |
| `PUT /v1/groups/{group_id}/members/{user_id}` | Add a member; adding an existing member changes nothing |
| `DELETE /v1/groups/{group_id}/members/{user_id}` | Remove a direct membership |

Deleting a user removes that user's memberships without `force`. An organization with groups requires `force` to delete, and `force` removes its groups. `GET /v1/tree/organization/{id}` and `GET /v1/tree/group/{id}` show groups, but not their members.

```bash
magentos groups create --name engineering --organization-id <organization-id>
magentos groups create --name platform --organization-id <organization-id> --parent-group-id <group-id>
magentos groups add-member --group-id <group-id> --user-id <user-id>
magentos groups members --group-id <group-id> --include-descendants
```

## Tags

Projects, repositories, and tasks carry key/value tags. A key is unique on its resource, and setting it again replaces its value. Keys are at most 63 lower-case letters, digits, `_`, `.`, or `-`, starting with a letter or digit. Values are at most 255 characters without control characters, and may be empty for a bare tag.

| Method and path | Purpose |
| --- | --- |
| `GET /v1/tags/{resource}/{id}` | List a resource's tags by key |
| `PUT /v1/tags/{resource}/{id}/{key}` | Set a tag from a `{"value": "..."}` body |
| `DELETE /v1/tags/{resource}/{id}/{key}` | Remove a tag |

`{resource}` is `project`, `repository`, or `task`. `GET /v1/projects`, `/v1/repositories`, and `/v1/tasks` accept one `tag` filter: `tag=key` matches any value and `tag=key=value` matches exactly. URL-encode the inner `=` if your client requires it. Tags never block deleting their resource and are removed with it. Setting a tag does not change a task's `version`.

```bash
magentos tags set task <task-id> team=payments
magentos tags remove task <task-id> team
magentos get tasks --tag team=payments
```

## Selected user

The API has no authentication. A client may name the user it acts as in the `X-Magentos-User` header, which must be a UUID. The value is **an unverified claim**: the API records it as `actor` on every [change log](#change-log) entry and on group, membership, and tag audit events, does not check that the user exists, and never uses it for access decisions. A malformed value is rejected with `400` on every `/v1` route, reads included.

The CLI sends the header on every request. Select a user once, or set `MAGENTOS_USER_ID`, which takes precedence:

```bash
magentos users use <user-id>     # checks the user exists, stores it in the config directory
magentos users current
magentos users clear
MAGENTOS_USER_ID=<user-id> magentos get groups --mine
```

The selection is stored in `$XDG_CONFIG_HOME/magentos/context.json`, or `~/.config/magentos/context.json`. `groups add-member` and `groups remove-member` default to the selected user, and `get --mine` uses it as `--user-id`. `--mine` on groups returns direct memberships only.

## Change log

The change log is the book of every modification. PostgreSQL row triggers write it in the same transaction as the change, so cascades, forced deletes, and manual SQL are all recorded, and a rolled-back change leaves no entry. Failed requests and reads are not recorded. History starts when migration `0012` runs: earlier changes are not backfilled.

| Method and path | Purpose |
| --- | --- |
| `GET /v1/logs` | Read everything, newest first |
| `GET /v1/logs/{resource}/{id}` | Read one resource's history |
| `GET /v1/logs/{entry_id}` | Read one entry |

`{resource}` is any public resource kind. A resource's history stays readable after it is deleted, so an unknown ID returns an empty page rather than `404`. It contains the row's own changes and those of rows that directly reference it, such as a task's tags and leases or a project's repositories. Tasks therefore appear under their repository but not under its project. A change stays filed under a parent it was detached from.

Both lists accept `table`, `change` (`insert`, `update`, or `delete`), `operation` (such as `tasks.claim`), `actor`, `request_id`, `since`, `until` (RFC 3339, `since` inclusive, `until` exclusive), `before`, and `limit` (default 50, maximum 200). Pass a page's `next_before` as `before` to read the next page. A page does not include transactions still in flight, whose entries may later appear behind your cursor.

```json
{
  "id": 42,
  "occurred_at": "2026-11-04T10:15:00Z",
  "transaction_id": 9182,
  "table": "tasks",
  "record_key": "0f3c...",
  "change": "update",
  "resources": ["0f3c...", "a71e..."],
  "actor": "5d2b...",
  "request_id": "6c1f...",
  "operation": "tasks.claim",
  "before": {"status": "ready", "version": 1},
  "after": {"status": "claimed", "version": 2},
  "delta": {
    "status": {"before": "ready", "after": "claimed"},
    "version": {"before": 1, "after": 2}
  }
}
```

`before` and `after` hold the full row (shortened above), and `delta` lists the fields that differ. `request_id` matches the `X-Request-Id` response header. `operation` and `request_id` are empty for manual SQL. Updates that change nothing are not recorded. Every lease renewal is an entry, so the log grows with agent heartbeats.

Credential material never enters the log: the triggers strip ciphertext, nonces, wrapped keys, and OAuth state hashes before writing. The log does keep ordinary fields such as user names after a resource is deleted. Triggers reject `UPDATE`, `DELETE`, and `TRUNCATE` on the table, which stops application mistakes but not a database administrator.

```bash
magentos logs list --table tasks --change update
magentos logs resource task <task-id>
magentos logs show 42
```

Audit events and the change log answer different questions: events record domain intent and feed the outbox, while the change log records resulting state.

## Reading from trackers

Connections can read repositories and issues from the external tracker they
point at. The reads are synchronous, mutate nothing, and decrypt the
connection's credential only for the duration of the request; it is never
returned. Today only `github` connections have an adapter; other providers
return `422 UNSUPPORTED_OPERATION`.

| Method | Path | Purpose |
|---|---|---|
| `GET` | `/v1/connections/{connection_id}/discover` | List the repositories (or projects) the connection can reach |
| `GET` | `/v1/connections/{connection_id}/issues` | List issues of one repository or project |
| `GET` | `/v1/connections/{connection_id}/issue` | Read one issue |

Results are normalized across providers. Lists return
`{"items": [...], "next_cursor": "..."}`; pass `next_cursor` back as `cursor`
to read the next page (it is absent on the last page and must be treated as
opaque). `limit` defaults to 30 and is capped at 100.

- `discover` items have `kind` (`repository` or `project`), `target`, `name`,
  `url`, and `default_ref`. Pass `target` to `issues`.
- `issues` requires `target` (for GitHub, `owner/repo`) and accepts `state`
  (`open`, `in_progress`, or `done`; omitted means every state), `limit`, and
  `cursor`. GitHub pull requests are not returned.
- `issue` requires `external_id`, the canonical identifier returned in issue
  results (for GitHub, `owner/repo#42`). URL-encode `#` as `%23`.
- An issue has `external_id`, `title`, `description`, `state`, `url`, `labels`,
  `assignees`, `updated_at`, and `version` (an opaque change marker).

GitHub issues are either open or done, so `state=in_progress` returns
`422 UNSUPPORTED_OPERATION`. For GitHub Enterprise Server, set the
connection's `base_url` to its REST API root (for example
`https://ghe.example.com/api/v3`).

```bash
magentos connections discover --connection-id "$connection_id"
magentos issues list --connection-id "$connection_id" --target acme/app --state open
magentos issues get --connection-id "$connection_id" --external-id 'acme/app#42'
```

Failures are reported with the codes in the [error envelope](#error-envelope).
Until request authentication exists (see the
[connection roadmap](CONNECTIONS.md#roadmap)), anyone who can reach the API can
read through any connection, like every other endpoint.

## Idempotent mutations

Every project, repository, task, and change mutation (`POST /v1/projects`, `/v1/repositories`, `PUT /v1/repositories/{repository_id}/connection`, `POST /v1/tasks`, `/v1/tasks/{task_id}/claim`, `/renew`, `/release`, and `/changes`) requires an `Idempotency-Key` header of at most 255 characters. A missing or oversized key returns `400 VALIDATION_FAILED`. Magentos stores successful responses for 24 hours.

Organization, user, and connection creation do not take an idempotency key yet (see the [connection roadmap](CONNECTIONS.md)).

- Keys are scoped per operation (`projects.create`, `repositories.create`, `repositories.set_connection`, `tasks.create`, `tasks.claim`, `tasks.renew`, `tasks.release`, `changes.propose`), so the same key may be used for a project and a task without conflict.
- Repeating the same operation, input, and key returns the original response and creates nothing new.
- Reusing a key with different input returns `409 IDEMPOTENCY_KEY_REUSED`.
- Concurrent requests with the same key are serialized; the later request receives the first request's result.
- Failed requests are rolled back and leave no record, so they can be retried with the same key.
- After 24 hours the key is discarded and the request runs again.

Each successful mutation also appends an audit event (for example `magentos.task.claimed.v1`) and an outbox row in the same transaction.

## Resource deletion and context trees

`DELETE` requires an `Idempotency-Key`. A delete with dependent records returns
`409 CONFLICT`; append `?force=true` to explicitly remove owned descendants or
detach references (for example repository and tracker-link connection
references). Audit events are retained and a delete event is appended.

Use `magentos delete <resource> <id> [--force]` for deletion and
`magentos tree <resource> <id>` for the corresponding typed context hierarchy.

## Tasks and the authority chain

A task points at a repository and a fixed `base_sha`. Authority is reached
through the chain task, repository, project, direct owner, and the repository's
Git connection (see [Connections](CONNECTIONS.md#tasks-and-connections)).
`GET /v1/tasks/{task_id}` returns the task fields together with that chain:

```json
{
  "id": "...", "status": "claimed", "base_sha": "...", "version": 2,
  "project_id": "...",
  "owner": {"owner_type": "organization", "owner_id": "..."},
  "repository": {
    "id": "...", "git_remote_url": "https://example.com/repo.git",
    "default_ref": "refs/heads/main", "connection_id": "..."
  },
  "lease": {"holder_id": "...", "epoch": 1, "expires_at": "..."},
  "external_link": null
}
```

Credential material is never returned. `lease` is `null` until the first claim;
after a release or expiry it still shows the last holder, with a past
`expires_at`.

`POST /v1/tasks` fails with `404 NOT_FOUND` when the repository does not exist.
It accepts an optional tracker link:

```json
{
  "repository_id": "...", "title": "Fix login", "base_sha": "...",
  "external_link": {
    "connection_id": "...", "external_id": "PROJ-1",
    "url": "https://tracker.example.com/PROJ-1"
  }
}
```

The connection must be owned by the repository's project or by that project's
direct user or organization owner; otherwise the request fails with
`409 CONFLICT`. A ticket (provider, connection, `external_id`) can be linked to
one task only. Magentos stays authoritative for execution state; the link only
identifies the ticket.

`GET /v1/tasks` accepts `repository_id`, `status` (`ready`, `claimed`,
`running`, `blocked`, `change_proposed`, `completed`, `failed`, `cancelled`),
and `limit` (default 50, maximum 200, zero is rejected). Tasks are returned
oldest first as `{"tasks": [...]}`.

## Task leases

A lease gives one agent exclusive authority over a task. Every claim issues a
monotonic **fencing epoch**: `1` on the first claim, then one more for each
later claim. Operations that act on a lease must present the epoch they were
issued, and the server rejects any other epoch.

- **Claim.** Repeating the same task, agent, lease duration, and key returns the original lease response. An unexpired lease blocks every claimant, its holder included; the holder extends it with renew. An expired lease can be claimed by anyone, and the epoch increases.
- **Renew.** Extends the lease to now plus the requested duration. The epoch does not change. A stale epoch fails with `409 STALE_LEASE`; an expired lease fails with `409 CONFLICT` and cannot be revived. A caller that does not hold the lease also receives `409 CONFLICT`.
- **Release.** Returns the task to `ready` and expires the lease immediately. The epoch is kept, so the next claim continues the sequence. A holder whose lease lapsed but was not taken over may still release.
- **Duration.** Requested durations are capped at 300 seconds, and zero is rejected with `400 VALIDATION_FAILED`.
- **Retry budget.** Each claim consumes one of the task's `max_attempts` (default 3). A task with no attempts left fails with `409 CONFLICT`. Release does not refund an attempt.
- Lease expiry is evaluated with PostgreSQL time, not the API host clock.

```bash
curl -sS -X POST "http://127.0.0.1:8080/v1/tasks/$task_id/claim"   -H 'content-type: application/json'   -H 'Idempotency-Key: claim-login-001'   --data '{
    "agent_id": "00000000-0000-4000-8000-000000000001",
    "requested_lease_seconds": 120
  }'

curl -sS -X POST "http://127.0.0.1:8080/v1/tasks/$task_id/renew"   -H 'content-type: application/json'   -H 'Idempotency-Key: renew-login-001'   --data '{
    "agent_id": "00000000-0000-4000-8000-000000000001",
    "lease_epoch": 1,
    "requested_lease_seconds": 120
  }'
```

The equivalent CLI commands are `tasks create|get|list|claim|renew|release`.
Each mutation emits an audit event: `magentos.task.created.v1`,
`magentos.task.claimed.v1`, `magentos.task.lease_renewed.v1`, and
`magentos.task.released.v1`.

## Proposing a change

An agent that holds a task's lease publishes its result by pushing a branch and
proposing it. A change is the immutable pair of the task's `base_sha` and the
`result_sha` the branch points at. Only its `status` moves after it is
proposed.

```bash
magentos changes propose --task-id "$task_id" --agent-id "$agent_id" \
  --lease-epoch 1 --result-sha "$result_sha" --branch magentos/task-1
magentos changes get --change-id "$change_id"
```

```json
{
  "agent_id": "00000000-0000-4000-8000-000000000001",
  "lease_epoch": 1,
  "result_sha": "b2c1...",
  "branch": "magentos/task-1"
}
```

`result_sha` is a full SHA-1 or SHA-256 object ID, stored in lower case.
`branch` is a short branch name without `refs/heads/`. It may not start with
`-` or `refs/`, and it follows the core rules of `git check-ref-format` (no
spaces, `..`, `@{`, `//`, trailing `.` or `/`, or `.lock` suffix). A malformed
value returns `400 VALIDATION_FAILED`.

The agent's word is not evidence, so Magentos checks the branch itself, with the
credential of the repository's connection, before it records anything. The
response is `201` with the change:

```json
{
  "id": "...", "task_id": "...", "proposed_by": "...", "lease_epoch": 1,
  "base_sha": "a1...", "result_sha": "b2...", "branch": "magentos/task-1",
  "status": "proposed", "version": 1, "created_at": "..."
}
```

What happens, in order:

1. **A repeat is replayed.** A request that already succeeded under the same
   key returns its stored change without asking the Git host, even if the
   branch moved since. The same key with other input returns
   `409 IDEMPOTENCY_KEY_REUSED`.
2. **The lease is checked first.** A caller that does not hold the lease at the
   epoch it presents, or whose lease expired, or whose task cannot take a
   change, is refused with `409` (`STALE_LEASE` for a superseded epoch,
   `CONFLICT` otherwise) before any call to the Git host. This keeps the
   connection's credential from being used to read branches for anyone else.
3. **The Git host is asked** whether the branch points at `result_sha` and
   builds on the task's `base_sha`. Otherwise the call fails with
   `409 CONFLICT` and says where the branch points, or that it has no commits
   beyond the base or does not descend from it. A branch the host does not
   know returns `404 NOT_FOUND`.
4. **The change is recorded** in one transaction that repeats the lease and
   state checks under lock, copies `base_sha` from the task, and moves the task
   to `change_proposed`.

A task has at most one open change, and a result commit can be proposed only
once per task. A second proposal for a task that already has one, even with a new
key, returns `409 CONFLICT`. The result must differ from the task's `base_sha`.

A change can be proposed only for a repository whose connection has a Git host
adapter; today that is `github`. A repository without a connection, or with a
connection of another provider, returns `422 UNSUPPORTED_OPERATION`: a result
that cannot be checked is not accepted. The connection's token needs read
access to the repository's contents. The branch is verified at the moment of
the proposal only.

Each proposal emits `magentos.change.proposed.v1` on the change and
`magentos.task.change_proposed.v1` on the task. `DELETE` of a task, repository,
project, organization, or user that has changes requires `force`, which removes
them.

## Error envelope

All current API failures return JSON in this shape:

```json
{
  "code": "CONFLICT",
  "message": "task already has an active lease",
  "retryable": false
}
```

| Code | Status | Meaning |
|---|---|---|
| `VALIDATION_FAILED` | 400 | Invalid input, or a missing or oversized idempotency key |
| `NOT_FOUND` | 404 | The task, repository, project, user, or organization does not exist |
| `CONFLICT` | 409 | Active lease, non-claimable state, exhausted retry budget, lease not held or expired, unusable or inactive (revoked, reconnect-required) connection, an already-linked ticket, a task that cannot take a change or already has one, a result already proposed, or a branch that does not hold the proposed result |
| `STALE_LEASE` | 409 | The presented fencing epoch is not the current one |
| `IDEMPOTENCY_KEY_REUSED` | 409 | The key was used with different input |
| `UNSUPPORTED_OPERATION` | 422 | The connection's provider has no adapter for the operation, or the provider cannot express the request (for example `in_progress` on GitHub) |
| `PROVIDER_ERROR` | 502 | The tracker rejected the connection's credentials or denied access (`retryable: false`; reconnect the connection), or was unreachable or returned an unexpected response (`retryable: true`) |
| `PROVIDER_RATE_LIMITED` | 503 | The tracker throttled the request; `Retry-After` carries the wait in seconds when the tracker supplied it |
| `INTERNAL_ERROR` | 500 | Unexpected failure |

A tracker reporting that a repository or issue does not exist is returned as
`404 NOT_FOUND`, and a request the tracker rejects as malformed is returned as
`400 VALIDATION_FAILED`.

Error codes are machine-readable. Clients must use the code and HTTP status for control flow, not the human-readable message.
