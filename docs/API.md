# API Conventions

The canonical API is versioned under `/v1`. CLI, MCP, and the Web UI must use these domain operations rather than duplicating business rules.

For connection ownership, credential encryption, provider setup, operational
security, and CLI/API examples, see [Connections](CONNECTIONS.md).

The CLI keeps API versions out of its command syntax. Use `--api-version v1`
(or `MAGENTOS_API_VERSION=v1`) to choose an endpoint version:

```bash
export MAGENTOS_TOKEN="$operator_token"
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
| `GET` | `/v1/me` | Describe the caller and the operations its token may call |
| `POST` | `/v1/organizations` | Create an organization principal |
| `POST` | `/identity/v1/users` | Invite a person: an account of the [identity service](IDENTITY.md#accounts), which becomes a user here |
| `GET` | `/v1/users`, `/v1/users/{id}` | Read users: the control plane's copy of the accounts |
| `POST` | `/v1/projects` | Create a project |
| `PATCH` | `/v1/projects/{project_id}` | Rename the project or set its lease cap (operator only, see [Task leases](#task-leases)) |
| `PATCH` | `/v1/organizations/{id}`, `/v1/groups/{id}`, `/v1/connections/{id}` | Rename (operator only, see [Organising the catalog](#organising-the-catalog)) |
| `PATCH` | `/identity/v1/users/{id}` | Change a user's display name or email, at the identity service |
| `POST` | `/v1/groups/{group_id}/move` | Move a group within its organization |
| `GET`, `POST` | `/v1/projects/{project_id}/move` | Preview, then move a project to another owner |
| `GET`, `POST` | `/v1/repositories/{repository_id}/move` | Preview, then move a repository to another project |
| `POST` | `/v1/repositories` | Register a Git repository |
| `PUT` | `/v1/repositories/{repository_id}/connection` | Point a repository at another connection, or detach it |
| `POST` | `/v1/connections` | Register a provider or generic Git connection |
| `POST` | `/v1/connections/oauth/authorize` | Begin a PKCE OAuth authorization |
| `POST` | `/v1/connections/oauth/complete` | Exchange the code a browser or localhost listener captured |
| `POST` | `/v1/connections/oauth/device` | Begin a device authorization: a code to enter at the provider |
| `POST` | `/v1/connections/oauth/device/poll` | Ask whether the operator agreed; creates the connection when they did |
| `POST` | `/v1/tasks` | Create a ready task from a fixed Git object ID |
| `GET` | `/v1/tasks` | List tasks with their current lease, optionally filtered by repository and state |
| `GET` | `/v1/tasks/{task_id}` | Read a task with its owner, repository, Git connection, and lease |
| `POST` | `/v1/projects/{project_id}/agents` | Register an agent (see [Authentication](#authentication)) |
| `POST` | `/v1/tasks/next` | Claim the best eligible task of the agent's project (see [Choosing the next task](#choosing-the-next-task)) |
| `POST` | `/v1/tasks/{task_id}/claim` | Acquire or replay a task lease |
| `POST` | `/v1/tasks/{task_id}/renew` | Extend a lease the caller holds |
| `POST` | `/v1/tasks/{task_id}/release` | Give a claimed task back, as its holder or as the operator |
| `POST` | `/v1/tasks/{task_id}/changes` | Publish the result of a leased task as a change, after the Git host confirms it |
| `GET` | `/v1/changes` | List changes by task, repository, and state, oldest first |
| `GET` | `/v1/changes/{change_id}` | Read a proposed change |
| `DELETE` | `/v1/{resource}/{id}` | Delete one organization, user, project, repository, connection, task, or group |
| `GET` | `/v1/tree/{resource}/{id}` | Return the typed ownership-context tree |

`base_sha` must be a 40-character SHA-1 or 64-character SHA-256 hexadecimal Git object ID.

## Resource ownership and connections

Organizations and users are top-level principals. Every project has exactly one
owner specified as an organization or user, and every repository belongs to one
project. Responses include a canonical URI-style Magentos Resource Name (MRN),
for example `mrn:io.magentos:organization:{uuid}`. Tasks, changes, agents, and
agent tokens carry one too (`mrn:io.magentos:task:{uuid}`, `change`, `agent`,
`agent_token`). The `id` stays the bare UUID that routes and request bodies use;
the `mrn` is the name to show, log, and quote. A lease has no identity of its
own, so it has no MRN: it is the lease of a task.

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
`io.magentos.repository.connection_changed.v1` carries `previous_connection_id`.
Changes already proposed keep the verification they had; the next call to the
Git host uses the new connection. This is an operator action: agent tokens
get `403 FORBIDDEN`.

```bash
magentos repositories set-connection --repository-id "$REPOSITORY_ID" \
  --connection-id "$CONNECTION_ID"
magentos repositories set-connection --repository-id "$REPOSITORY_ID" --detach
```

### A repository's integration policy

`PATCH /v1/repositories/{repository_id}` sets how the worker integrates the
repository's changes, and also takes a new `name` (unique within the project),
`git_remote_url`, and `default_ref` (`main` is stored as `refs/heads/main`).
It requires an `Idempotency-Key`; omitted fields keep their value, and at least
one must be present.

```json
{ "required_approvals": 2, "merge_method": "squash" }
```

`required_approvals` (0 to 10, default `1`) is how many operator approvals a
change needs before the worker merges it. With `0`, a change merges as soon as
its checks pass, so nothing a person read stands between an agent and the
target branch. `merge_method` is `merge` (default), `squash`, or `rebase`.
`agent_environment` names the [environment](SECRETS.md) the repository's tasks
run with unless a task names one; an empty string clears it, leaving agents
only the base layers. Repository responses carry all three fields
(`agent_environment` is `null` when none is set). An out-of-range value,
another method, or an invalid environment name is `400 VALIDATION_FAILED`. The event
`io.magentos.repository.updated.v1` carries the updated repository. This is an
operator action: agent tokens get `403 FORBIDDEN`.

### Where a repository stands

`GET /v1/repositories/{repository_id}/head` asks the repository's Git host
where its default ref points now, the base a new task usually starts from:

```json
{
  "repository_id": "...", "ref": "refs/heads/main",
  "sha": "c0ffee...", "connection_id": "...", "target": "acme/app"
}
```

Nothing is stored. `target` is the host's name for the repository: pass it
with `connection_id` to [`GET /v1/connections/{connection_id}/issues`](#reading-from-trackers)
to list the issues a task may mirror. A repository without a connection is
`422 UNSUPPORTED_OPERATION`. Operators only.

### Reading a repository's code

`GET /v1/repositories/{repository_id}/tree` lists one directory and
`GET /v1/repositories/{repository_id}/file` reads one file, both as the
repository's Git host has them. Nothing is stored and nothing is cloned: the
host is asked each time, through the repository's connection.

| Query | Meaning |
| --- | --- |
| `path` | Path from the repository root, such as `src/lib.rs`. Empty or absent reads the root directory. |
| `ref` | A branch name or a full commit SHA. The repository's default branch when absent. |

```json
{
  "repository_id": "...", "commit_sha": "c0ffee...", "path": "src",
  "entries": [
    {"name": "util", "path": "src/util", "kind": "directory", "size": null, "sha": "..."},
    {"name": "lib.rs", "path": "src/lib.rs", "kind": "file", "size": 1204, "sha": "..."}
  ],
  "truncated": false
}
```

A branch is resolved to a commit once, and the answer names it in
`commit_sha`. A client that keeps browsing sends that commit back as `ref`, so
every directory and file it shows describes the same tree even if the branch
moves meanwhile. Entries list directories first, then the rest, each by name;
`kind` is `file`, `directory`, `symlink`, or `submodule`, and symlinks and
submodules are listed but never followed. `truncated` is true when the host
left entries out of a very large directory.

The file answer carries the text, or the reason it does not:

```json
{
  "repository_id": "...", "commit_sha": "c0ffee...", "path": "src/lib.rs",
  "sha": "...", "size": 1204, "content": "fn main() {}\n", "omitted": null
}
```

A file over 1 MiB, or one that is not UTF-8 text, comes back with
`content: null` and `omitted` set to `too_large` or `binary`: the file exists
and is described, so a client shows that instead of an error. A `path` that
leaves the repository (a leading slash, an empty, `.`, or `..` segment, a
backslash, or a control character), a `ref` that is neither a SHA nor a
branch name, and an unknown query parameter are `400 VALIDATION_FAILED`
before the host is called. A missing path or ref is `404 NOT_FOUND`; a
directory read as a file, or a file read as a directory, is `400`; a
repository without a connection is `422 UNSUPPORTED_OPERATION`.

Operators only, with the capability `io.magentos.code.read`: agent tokens get
`403 FORBIDDEN`. An agent works in its own checkout and does not need the
control plane to read code. The host sees the connection's credential, which
never reaches the caller.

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

## Roles

Who may do what is decided from roles (see [Authorization](AUTHORIZATION.md)).
A role is predefined (`viewer`, `member`, `admin`, `owner`) or custom: a named
set of the permissions people can be given, defined for the whole deployment.
A **role binding** gives one role to a user or a group on one organization, one
project, or one agent someone registered.

| Method and path | Purpose | Who may call it |
| --- | --- | --- |
| `GET /v1/roles` | Every role, predefined first, then custom roles by name, each with its `permissions` | Everyone |
| `GET /v1/roles/{role_id}` | One custom role | Everyone |
| `POST /v1/roles` | Define a custom role: `name` (lower-case letters, digits, `-`, `_`; not a predefined name), optional `description`, `permissions` | `role.manage` on the whole deployment |
| `PATCH /v1/roles/{role_id}` | Change what of `name`, `description`, `permissions` is given; new permissions apply to every binding of the role at once | `role.manage` on the whole deployment |
| `DELETE /v1/roles/{role_id}` | Delete a custom role; `409 CONFLICT` while a binding gives it | `role.manage` on the whole deployment |
| `GET /v1/role-bindings` | Bindings, filtered by `user_id`, `group_id`, `organization_id`, `project_id`, `agent_id`, `role_id`, `limit`. Bindings on an agent show only to whoever holds a role on it or `agent.read_any` where it sits | Everyone |
| `POST /v1/role-bindings` | Give a role: `role` (a predefined name or a custom role's id), exactly one of `user_id` and `group_id`, exactly one of `organization_id`, `project_id`, `agent_id` | `role.manage` on that scope, and every permission the role gives there |
| `DELETE /v1/role-bindings/{binding_id}` | Take back a role | `role.manage` on the binding's scope |

The mutations take an `Idempotency-Key`. Giving answers `201` with the
binding:

```json
{
  "id": "…", "role": "member", "role_name": "member",
  "user_id": "…", "group_id": null,
  "organization_id": null, "project_id": "…", "agent_id": null,
  "created_by": "…", "created_at": "2026-12-15T12:00:00Z"
}
```

| Failure | Answer |
| --- | --- |
| The caller lacks `role.manage` on the scope, or a permission of the role there (the message names it) | `403 FORBIDDEN` |
| An unknown scope, for a caller who could not give roles everywhere | `403 FORBIDDEN`, so a refusal never tells whether it exists |
| An unknown user, group, scope, role, or binding | `404 NOT_FOUND` |
| The subject already holds the role there; an agent no one owns; a custom role still given | `409 CONFLICT` |

```bash
magentos roles list
magentos roles define --name reviewer --permission io.magentos.change.review --permission io.magentos.task.read
magentos roles give --role member --user-id <user-id> --project-id <project-id>
magentos roles give --role <role-id> --group-id <group-id> --organization-id <organization-id>
magentos roles bindings --project-id <project-id>
magentos roles take-back --binding-id <binding-id>
```

## Tags

Projects, repositories, tasks, and agents carry key/value tags. A key is unique on its resource, and setting it again replaces its value. Keys are at most 63 lower-case letters, digits, `_`, `.`, or `-`, starting with a letter or digit. Values are at most 255 characters without control characters, and may be empty for a bare tag.

| Method and path | Purpose |
| --- | --- |
| `GET /v1/tags/{resource}/{id}` | List a resource's tags by key |
| `PUT /v1/tags/{resource}/{id}/{key}` | Set a tag from a `{"value": "..."}` body |
| `DELETE /v1/tags/{resource}/{id}/{key}` | Remove a tag |

`{resource}` is `project`, `repository`, `task`, or `agent`. Only the operator sets and removes tags; an agent token gets `403 FORBIDDEN`, so an agent cannot grant itself requirements. `GET /v1/projects`, `/v1/repositories`, and `/v1/tasks` accept one `tag` filter: `tag=key` matches any value and `tag=key=value` matches exactly. URL-encode the inner `=` if your client requires it. Tags never block deleting their resource and are removed with it. Setting a tag does not change a task's `version`.

```bash
magentos tags set task <task-id> team=payments
magentos tags remove task <task-id> team
magentos get tasks --tag team=payments
```

**Requirements and capabilities.** A task tag `io.magentos.task.requires.<kind>.<name>` is a requirement: `POST /v1/tasks/next` hands the task only to an agent that offers the capability, through its own tag `io.magentos.agent.<kind>.<name>` (set by an administrator) or a fact its [runner host](#runner-hosts) reports. An agent tag overrides the host's fact of the same kind and name. Every other task tag is ignored when choosing a task, and `task_claim` by ID does not check requirements: they route work, they grant nothing.

| Kind | Offered value | Requirement value |
| --- | --- | --- |
| `label` | any text | empty (offered, any value), `x`, or `in:a\|b` |
| `hardware` | such as `nvidia-l4` | empty, `x`, or `in:a\|b` |
| `software` | a version, such as `1.90` | empty, `x`, `in:a\|b`, or `>=1.85` (also `>`, `<=`, `<`, `=`) |
| `capacity` | a quantity, such as `16gib` | a quantity, **reserved while the task runs** |

A quantity is a decimal number with an optional unit: `m` (thousandths, as CPU millicores: `500m`), `k`, a decimal size (`b`, `kb`, `mb`, `gb`, `tb`), or a binary one (`kib`, `mib`, `gib`, `tib`). A capacity is shared by every agent of a runner host, whatever their project: a task requiring `capacity.memory=6gib` is eligible only while that much is free on the host, after the requirements of the tasks its agents hold live leases on. Picks on one host take turns, so two agents never count the same free capacity. Versions compare number by number (`1.85` < `1.90`), ignoring a leading `v` and anything after `-` or `+`. A requirement value that is not a constraint of its kind is refused with `400 VALIDATION_FAILED`.

```bash
magentos tags set task <task-id> io.magentos.task.requires.hardware.gpu=in:nvidia-l4|nvidia-a100
magentos tags set task <task-id> io.magentos.task.requires.capacity.memory=8gib
magentos tags set task <task-id> io.magentos.task.requires.software.rust='>=1.85'
magentos tags set agent <agent-id> io.magentos.agent.label.team=payments
```

The former `requires.<name>` tags are labels: migration 0030 rewrote them as `io.magentos.task.requires.label.<name>` and `io.magentos.agent.label.<name>`, and `requires.<name>` is still read as a label, on tasks and agents alike, for one release. The CLI warns when it sets one.

## Scoped secrets

Secrets that agents receive as environment variables while they hold a task's lease; see [SECRETS.md](SECRETS.md). Values are written to the vault and never returned by the management routes, which list names, exposure, and version only. Without a secret store configured, every route below answers `404 SECRETS_DISABLED`.

| Method and path | Purpose |
| --- | --- |
| `GET /v1/{organizations,users,projects}/{id}/secrets` | List a scope's secrets, without values |
| `PUT /v1/{organizations,users,projects}/{id}/secrets/{name}` | Set a secret from a `{"value": "...", "exposure": "checks"}` body |
| `DELETE /v1/{organizations,users,projects}/{id}/secrets/{name}` | Delete a secret and every version of its value |
| `GET /v1/tasks/{task_id}/secrets?lease_epoch=N` | The task's secrets with their values, for the agent holding that lease |

Only administrators manage secrets (`io.magentos.secret.manage`); `PUT` and `DELETE` take an `Idempotency-Key`, and the request hash leaves the value out. `exposure` is `checks` (the default) or `harness`. Only an agent reads values (`io.magentos.task.secrets`), with the epoch of a live lease on the task: another epoch, a lapsed lease, or another agent gets `409`. It receives its project's secrets and its project owner's, the project's winning on a shared name. The response carries `Cache-Control: no-store`, takes no idempotency key so that no value is stored, and each read is recorded in the change log. An unreachable vault answers `503 SECRET_STORE_UNAVAILABLE`, which is retryable.

## Authentication

Every `/v1` request carries a bearer token; `/healthz` and `/readyz` stay open.

```text
Authorization: Bearer <token>
```

The API holds no credential. The [identity service](IDENTITY.md) does, and
signs short-lived access tokens (EdDSA JWTs, five minutes) that the API checks
locally against the service's published keys. A client may send either:

- **an access token** it got from `POST /identity/v1/token`, which the API
  verifies without calling the identity service; or
- **a credential**: the operator token or an agent key. The API exchanges it at
  the identity service and keeps the access token, under the credential's
  SHA-256, until shortly before it expires. Clients that send the operator
  token or an agent key keep working unchanged.

The API forwards `/identity/*` to the identity service
(`MAGENTOS_IDENTITY_URL`), so clients reach both through one origin. It checks
the access token's issuer (`MAGENTOS_IDENTITY_ISSUER`, by default
`<MAGENTOS_IDENTITY_URL>/identity`) and its audience, `io.magentos`.

It forwards `/analytics/*` the same way to the analytics service
(`MAGENTOS_ANALYTICS_URL`, see [ANALYTICS.md](ANALYTICS.md)), which checks
tokens itself. Answers pass as they arrive, so the stream of
`GET /analytics/v1/live` reaches clients event by event (see
[ANALYTICS.md](ANALYTICS.md#live)). Without that variable, those routes answer `404
ANALYTICS_DISABLED`; while the service is away, `503 ANALYTICS_UNAVAILABLE`,
which is retryable. Every other route works without it.

There are two kinds of credential:

- **The operator token**, `MAGENTOS_OPERATOR_TOKEN`, set when the identity
  service starts. It may call every route. It must be at least 32 characters;
  generate one with `openssl rand -base64 32`.
- **Agent keys**, `mag_<8 characters>_<32 characters>`, issued per agent. An
  agent belongs to one project and may only read and work on that project's
  tasks: `GET /v1/me`, `GET /v1/tasks` and `GET /v1/tasks/{task_id}`,
  `POST /v1/tasks/next`, claim, renew, release, propose a change, `GET /v1/changes`, and
  `GET /v1/changes/{change_id}`. A task or change of another project is
  reported as `404 NOT_FOUND`, as if it did not exist. Agents usually reach
  these routes through the [MCP server](MCP.md).

A **user** signed in through an identity provider sends the access token the
identity service gave them (see [Identity](IDENTITY.md)). What they change is
recorded under their own id, as actor kind `user`. A user whose token carries
`instance_role: admin` may do everything the operator token may, including
releasing any lease and using the web shell. Any other user may do what the
roles they hold allow (see [Authorization](AUTHORIZATION.md)): everyone reads
tasks, changes, code, and the catalog, and the owner of a project, or whoever
holds a role on it or its organization, watches and steers its agents.

The agent is the token: next, claim, renew, release, and propose take no `agent_id`,
and a body that still sends one is refused with `400 VALIDATION_FAILED`, so an
outdated client fails instead of acting as someone else. The agent becomes the
lease holder and the change's `proposed_by`. Next, claim, renew, and propose need an
agent token; the operator, who holds no lease, gets `403 FORBIDDEN`. Release is
the exception: the operator may release a stuck lease (see
[Task leases](#task-leases)).

| Failure | Answer |
|---|---|
| No `Authorization` header, a header that is not `Bearer <token>`, an access token that is expired or not signed by the identity service, or a credential it refuses (unknown, revoked, or expired, or of a disabled agent) | `401 UNAUTHENTICATED` |
| An agent token on any other route | `403 FORBIDDEN` |
| A user's access token on a route that none of their roles allows | `403 FORBIDDEN` |
| A credential the identity service could not be asked about | `503 IDENTITY_UNAVAILABLE`, retryable, with `Retry-After` |

A revoked key or a disabled agent can no longer be exchanged, but an access
token already issued for it works until it expires: at most five minutes,
the identity service's `MAGENTOS_ACCESS_TOKEN_TTL_SECONDS`.

### Who am I

`GET /v1/me` describes the token and what it may do, so a client can offer only
the operations it would be allowed, instead of finding out from a `403`:

```json
{
  "principal": {"kind": "operator", "label": null},
  "server_version": "1.8.0",
  "capabilities": ["io.magentos.task.read", "io.magentos.task.release_any", "..."]
}
```

| Capability | Operator or administrator | Agent | Other user |
|---|---|---|---|
| `io.magentos.task.read`, `io.magentos.change.read` | yes | its project | yes |
| `io.magentos.code.read`, `io.magentos.catalog.read` | yes | no | yes |
| `io.magentos.attempt.watch`, `io.magentos.attempt.steer`, `io.magentos.agent.stop` | yes | no | with a role that holds it on a project or an organization, or owning an agent |
| `io.magentos.agent.read_any`, `io.magentos.agent.stop_any` | yes | no | with a role that holds it on a project or an organization |
| `io.magentos.attempt.watch_any`, `io.magentos.attempt.steer_any` | no | no | with a custom role that holds them; no predefined role does |
| `io.magentos.role.manage` | yes | no | as `owner` of a project or an organization, or owning an agent |
| `io.magentos.task.create`, `io.magentos.task.delete`, `io.magentos.tag.write`, `io.magentos.agent.manage`, `io.magentos.log.read`, `io.magentos.events.export` | yes | no | no |
| `io.magentos.task.lease`, `io.magentos.task.release_own`, `io.magentos.change.propose` | no | yes | no |
| `io.magentos.task.release_any`, `io.magentos.change.review`, `io.magentos.task.requeue`, `io.magentos.delivery.manage`, `io.magentos.catalog.manage` | yes | no | no |

[Authorization](AUTHORIZATION.md) says which role holds which capability.

A user's `principal` is `{"kind": "user", "user_id": "…", "admin": true}`.

The list is advice for user interfaces; every route still checks the token
itself. A capability a client does not know should be ignored.

### Agents and tokens

These routes need the operator. Agents live in the API; their keys live in the
identity service, which learns of each agent, its project, and its disabling
from the API's events, and which the API forwards `/identity` to.

| Method and path | Purpose |
| --- | --- |
| `POST /v1/projects/{project_id}/agents` | Register an agent: `{"name": "claude-code-1"}`, unique within the project, with an optional `harness` and `model` (see [Agent profile](#agent-profile)). It belongs to the person who registers it (`owner_id`); the operator's belongs to no one (`null`) |
| `GET /v1/projects/{project_id}/agents` | List a project's agents the caller sees: those no one owns, their own, and other people's where they hold `io.magentos.agent.read_any` ([Agents of one's own](AUTHORIZATION.md#agents-of-ones-own)) |
| `PATCH /v1/agents/{agent_id}` | Change an agent's `harness` and `model` |
| `POST /v1/agents/{agent_id}/disable` | Disable an agent; its keys can no longer be exchanged |
| `POST /identity/v1/agents/{agent_id}/tokens` | Issue a key: `{}` or `{"expires_in_seconds": 86400}` |
| `GET /identity/v1/agents/{agent_id}/tokens` | List an agent's keys, without secrets |
| `DELETE /identity/v1/agent-tokens/{token_id}` | Revoke a key |

Right after an agent is created, the identity service may not know it yet and
answers `404 AGENT_UNKNOWN`; the client, the CLI, and the console retry under
the same `Idempotency-Key` for up to 20 seconds.

All mutations take an `Idempotency-Key`. The response that issues a key is
the only place the key ever appears:

```json
{
  "id": "6a0e...",
  "agent_id": "2f4b...",
  "prefix": "Ab3dE5g7",
  "created_at": "2026-11-08T10:00:00Z",
  "expires_at": null,
  "revoked_at": null,
  "token": "mag_Ab3dE5g7_..."
}
```

The identity service stores the prefix and a SHA-256 of the key. Its change log strips
the hash, and the stored outcome of the issuing request has no `token`: a retry
with the same key returns the same metadata without it. A lost token cannot be
recovered; revoke it and issue another. Revoking or disabling twice keeps the
first time.

```bash
export MAGENTOS_TOKEN="$OPERATOR_TOKEN"
magentos agents create --project-id "$project_id" --name claude-code-1
magentos agents create --project-id "$project_id" --name local-qwen \
  --harness opencode --model qwen3-coder-30b
magentos agents update --agent-id "$agent_id" --model qwen3-coder-next
magentos agents tokens issue --agent-id "$agent_id"     # prints the token once
magentos agents tokens list --agent-id "$agent_id"
magentos agents tokens revoke --token-id "$token_id"
magentos agents disable --agent-id "$agent_id"
MAGENTOS_TOKEN="$agent_token" magentos tasks next
MAGENTOS_TOKEN="$agent_token" magentos tasks claim --task-id "$task_id"
```

`magentos agents enroll <name>` does the usual sequence in one command, with
the operator token. It reuses the project's agent of that name, or creates it
(`--harness`, `--model`), issues a token that expires (`--ttl`, `8h` by default;
`30m`, `2d`, or seconds), and writes into the working copy (`--dir`, default
`.`): `MAGENTOS_TOKEN` and `MAGENTOS_API_URL` in `.env`, which it adds to
`.gitignore` if missing, and the `magentos` server in `.mcp.json`, which
reads `${MAGENTOS_TOKEN}` and so can be committed. The project comes from
`--project-id`, or from `.magentos/project.json` written by `magentos init`.
It also writes `.magentos/agents/<name>.env` (mode 0600 on Unix): the API URL,
the agent's ID, name, harness, and model, its token, and the token's expiry,
which is what `magentos run` reads to start that agent. `--count N` enrols
`<name>-1` to `<name>-N` for the runner and leaves `.env` and `.mcp.json`
alone. Names that are not plain file names (letters, digits, `.`, `_`, `-`) get
no agent file. `.magentos/agents/`, `.magentos/runs/`, and
`.magentos/worktrees/` are added to `.gitignore`.
Each run issues a new token; revoke the old ones with `agents tokens revoke`.
It refuses, before issuing anything, when Git tracks `.env` or
`.magentos/agents/`: ignoring a tracked file does not keep it out of the next
commit.
When the working copy is a Git repository, `enroll` also points its
`magentos` remote at the [Git proxy](GIT_PROXY.md),
`<api>/git/<repository_id>.git`. The repository is the one `--repository-id`
names, or the one in `.magentos/project.json`. For a single agent, it makes Git
read the token from `magentos git-credential`, so no secret goes to
`.git/config`.
The web console's Agents page offers the same as **Enroll agent**.

The CLI reads the token from `--token` or `MAGENTOS_TOKEN` and trims the line
break a shell may add.

### Agent profile

An agent may record the `harness` that drives it (such as `codex-cli` or
`opencode`) and the `model` it runs (such as `qwen3-coder-30b`): each 1 to 100
characters, not blank, no control characters. Both are free text so that a new
model needs no migration, and both are optional.

They are **declarations, not proofs**. Magentos never calls a model, so it cannot
check them, and no authorization decision reads them; they exist so work can be
attributed and reported by model. Only the operator sets them: `PATCH
/v1/agents/{agent_id}` returns `403 FORBIDDEN` to an agent token, which cannot
rewrite what it is reported to run on.

```bash
curl -X PATCH "$MAGENTOS_API_URL/v1/agents/$agent_id" \
  -H "Authorization: Bearer $OPERATOR_TOKEN" -H "Idempotency-Key: $(uuidgen)" \
  -H 'Content-Type: application/json' \
  --data '{"harness": "goose", "model": null}'
```

An absent field is left as it is and `null` clears it. A body that changes
nothing, a blank or oversized value, or an unknown field (the name cannot be
changed) returns `400 VALIDATION_FAILED`. The CLI uses `--harness`, `--model`,
`--clear-harness`, and `--clear-model`.

The profile is **snapshotted** so that history stays correct when an agent is
upgraded: the claim copies it onto the lease (`holder_harness`, `holder_model`)
and the proposal copies it from the lease onto the change (`agent_harness`,
`agent_model`, immutable like `result_sha`). Updating an agent later changes
neither. A released lease keeps the snapshot of its last holder until the next
claim replaces it; an agent with no profile claims with none, never with the
previous holder's. `io.magentos.task.claimed.v1` carries `harness` and `model`,
`io.magentos.change.proposed.v1` carries `agent_harness` and `agent_model`, and
the update emits `io.magentos.agent.updated.v1`.

### Runner hosts

A runner host is the machine `magentos run` works on. Its capacity (cores,
memory, accelerators) is shared by every agent it runs, whatever their
project, so placement counts it once per host. The host chooses its own ID and
keeps it between runs; each session registers it with its own agent token:

```bash
curl -X PUT "$MAGENTOS_API_URL/v1/runner-hosts/$host_id" \
  -H "Authorization: Bearer $AGENT_TOKEN" -H "Idempotency-Key: $(uuidgen)" \
  -H 'Content-Type: application/json' \
  --data '{"name": "build-1", "hardware": {"arch": "arm64"},
           "capacity": {"cpu": "8", "memory": "16384mib"}, "software": {"git": "2.47.0"},
           "offer": {"min_priority": 10, "warm_only": true}}'
```

`offer` is optional: what the host accepts (`repositories`, `min_priority`,
`warm_only`, `max_wait_seconds`), hard limits on what the planner reserves
for it. See [PLACEMENT.md](PLACEMENT.md#the-runners-offer).

- `name` is 1 to 100 printable characters. `hardware`, `capacity`, and
  `software` hold at most 32 facts each, named with 1 to 64 of `a-z`, `0-9`,
  `_`, `-`, and `.`, each with a value of 1 to 100 printable characters.
  Otherwise `400 VALIDATION_FAILED`.
- The call links the calling agent to the host (`host_id` of the agent) and
  replaces the host's facts with these. It answers `200` with the host:
  `id`, `owner`, `name`, the facts, `agents` (the enabled agents linked to
  it), `registered_at`, and `reported_at`.
- The host belongs to the owner of the agent's project (`owner_type`
  `organization` or `user`), or to the project itself (`project`) when the
  project has no owner. An agent of a project under another owner gets
  `403 FORBIDDEN`: it cannot join another tenant's host.
- Agent tokens only: the operator is no host's agent (`403`).
- It emits `io.magentos.runner_host.registered.v1` with the host and the
  `agent_id`. Only a change to the facts is written to the change log;
  `reported_at` is not.

The facts are **reported**: runners are untrusted, so they may restrict where
work goes, never widen what an agent may do.

**Availability.** Every 30 seconds, the runner reports what the host's slots
are doing, as one of the host's agents:

`load` is optional: up to 8 percentages such as `cpu_percent` and
`memory_percent`, for display only. A server that predates it refuses the
field, and the runner then reports without it.

```bash
curl -X PUT "$MAGENTOS_API_URL/v1/runner-hosts/$host_id/availability" \
  -H "Authorization: Bearer $AGENT_TOKEN" -H "Idempotency-Key: $(uuidgen)" \
  -H 'Content-Type: application/json' \
  --data '{"slots": [{"agent_id": "...", "task_id": "...", "busy_until": "2026-12-01T19:00:00Z"},
                     {"agent_id": "..."}],
           "free_capacity": {"memory": "10gib"}, "warm_repositories": ["..."]}'
```

- One slot per agent session, each naming an agent that runs on the host,
  as the caller must: otherwise `403 FORBIDDEN`. A busy slot names its task.
  At most 64 slots and 64 warm repositories; `free_capacity` follows the
  rules of `capacity`.
- The answer is the report with its `reported_at`. The host's
  `availability` (in `GET /v1/runner-hosts/{host_id}` and the list) is the
  last report, or `null` once it is older than 90 seconds, three missed
  reports.
- Only a report that differs from the last one emits
  `io.magentos.runner_host.availability_reported.v1` and is written to the
  change log; the event adds each slot agent's `project_id`.
- `busy_until` is shown, never used: placement estimates when a slot frees
  from the claim time and the expected duration the server observed. Only a
  report that a slot is idle brings that time earlier, to now. `GET /v1/runner-hosts` (most
recently reported first, as `{"hosts": [...]}`) and `GET
/v1/runner-hosts/{host_id}` are for administrators; an agent token gets `403`.

### Who acts

Who acts comes from the bearer token alone; no header names a user. An agent
token acts as its agent, which the change log records as `actor`. The operator
token names no user, so the operator's changes are recorded with `actor_kind`
`operator` and no `actor`. Users who sign in with their own identity, and are
recorded as `actor`, come with the identity service, which is not part of this
release yet.

The `X-Magentos-User` header that earlier versions read as a label is no
longer read: a request that still sends it is attributed as if it did not.

### Browser clients

A web page served from another origin, such as a console on
`http://localhost:5173`, may call the API once its origin is listed in
`MAGENTOS_CORS_ALLOWED_ORIGINS`. List origins comma-separated and exactly as
browsers send them: scheme, host, and any non-default port, with no path or
wildcard, such as `https://console.example.com,http://localhost:5173`. The API
refuses to start on an entry that is not an origin. Unset, it allows no other
origin.

Pages still authenticate with a bearer token, so cookies are not allowed. CORS
lets them send `Authorization`, `Content-Type`, `Idempotency-Key`, and
`Last-Event-ID`, and read `X-Request-Id` and
`Retry-After`.

## Change log

The change log is the book of every modification. PostgreSQL row triggers write it in the same transaction as the change, so cascades, forced deletes, and manual SQL are all recorded, and a rolled-back change leaves no entry. Failed requests and reads are not recorded. History starts when migration `0012` runs: earlier changes are not backfilled.

| Method and path | Purpose |
| --- | --- |
| `GET /v1/logs` | Read everything, newest first |
| `GET /v1/logs/{resource}/{id}` | Read one resource's history |
| `GET /v1/logs/{entry_id}` | Read one entry |
| `GET /v1/logs/stream` | [Follow new commits as they happen](#streaming-the-change-log) |

`{resource}` is any public resource kind. A resource's history stays readable after it is deleted, so an unknown ID returns an empty page rather than `404`. It contains the row's own changes and those of rows that directly reference it, such as a task's tags and leases or a project's repositories. Tasks therefore appear under their repository but not under its project. A change stays filed under a parent it was detached from.

Both lists accept `table`, `change` (`insert`, `update`, or `delete`), `operation` (such as `tasks.claim`), `actor`, `actor_kind` (`operator`, `agent`, or `worker`), `request_id`, `since`, `until` (RFC 3339, `since` inclusive, `until` exclusive), `before`, and `limit` (default 50, maximum 200). Pass a page's `next_before` as `before` to read the next page. A page does not include transactions still in flight, whose entries may later appear behind your cursor; the [stream](#streaming-the-change-log) has no such gap.

```json
{
  "id": 42,
  "occurred_at": "2026-11-04T10:15:00Z",
  "transaction_id": 9182,
  "table": "tasks",
  "record_key": "0f3c...",
  "change": "update",
  "resources": ["0f3c...", "a71e..."],
  "actor_kind": "agent",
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

`actor_kind` says who acted: an `operator`, whose `actor` is the user label they sent, if any; an `agent`, whose `actor` is the agent; or the `worker`. Both are empty for manual SQL and for entries written before migration `0014`. `before` and `after` hold the full row (shortened above), and `delta` lists the fields that differ. `request_id` matches the `X-Request-Id` response header. `operation` and `request_id` are empty for manual SQL. Updates that change nothing are not recorded. Every lease renewal is an entry, so the log grows with agent heartbeats.

Credential material never enters the log: the triggers strip ciphertext, nonces, wrapped keys, and OAuth state hashes before writing. The log does keep ordinary fields such as user names after a resource is deleted. Triggers reject `UPDATE`, `DELETE`, and `TRUNCATE` on the table, which stops application mistakes but not a database administrator.

```bash
magentos logs list --table tasks --change update
magentos logs resource task <task-id>
magentos logs show 42
```

Audit events and the change log answer different questions: events record domain intent and feed the outbox, while the change log records resulting state.

### Streaming the change log

`GET /v1/logs/stream` sends the change log as [server-sent events](https://html.spec.whatwg.org/multipage/server-sent-events.html) while it happens, so that a console can keep its views current without polling. Like the rest of `/v1/logs`, it is for the operator only.

Each committed transaction is one event, holding the transaction's entries in the shape shown above, oldest first:

```text
id: 1834
event: io.magentos.change_log.committed.v1
data: {"position":1834,"transaction_id":9182,"committed_at":"2026-11-10T10:15:00.123Z","entries":[...]}
```

`position`, also the event `id`, follows commit order: once you have received a commit, no earlier one can still arrive. Some positions are never used, such as that of a transaction that failed while committing. Migration `0017` introduced positions and numbered the history before it in the order its transactions began writing.

| Request | First event |
| --- | --- |
| `Last-Event-ID: <id>` header | The commit after `<id>`. SSE clients send it when they reconnect. |
| `?after=<position>` | The commit after `<position>`; `after=0` replays the whole log |
| Neither | The next commit |

`Last-Event-ID` takes precedence over `after`. Both must be non-negative integers, or the answer is `400 VALIDATION_FAILED`. The stream opens with a frame holding only `id:`, the position it starts after: clients record it as the last event ID without dispatching an event, so one that reconnects before any commit still misses nothing.

`resource=<id>` keeps the entries filed under one resource, by the same rule as `GET /v1/logs/{resource}/{id}`, and `table=<name>` keeps one table's entries. A commit with no matching entry is not sent.

To show current state without missing a change, open the stream first, wait for its response headers, and only then read what you display over REST. The stream fixes its start before it answers, so every later commit arrives as an event; some may already be reflected in what you read, so apply each entry's `after` state or treat the event as a cue to read again. After a disconnect, reconnect with the last `id` you received. When the API shuts down it ends open streams, and clients resume the same way.

An idle stream sends a comment every 15 seconds so that proxies keep it open, and the response carries `X-Accel-Buffering: no` so that nginx passes events through at once.

From a terminal, `magentos logs watch` prints each commit as one line of JSON until interrupted. It takes `--table`, `--resource`, and `--after` as above, plus `--limit` to stop after that many commits, which suits scripts that wait for a change. After a dropped connection it reconnects and resumes after the last event it received, backing off while the API is unreachable. It gives up at once if the first connection fails or the API refuses one, for example over an expired token.

Rust programs, such as a terminal or desktop console, follow the stream with `ApiClient::change_log_stream` from the `magentos-client` crate, which `magentos logs watch` is built on. Each call to `next` returns `Connected` once the API accepts a connection, then each commit; it reports `Lost` and `Retrying` while it reconnects on its own, and fails only on a first connection that fails or a refusal that will not pass.

```bash
magentos logs watch --table tasks
magentos logs watch --resource <task-id> --limit 1
# Without the CLI:
curl -N -H "Authorization: Bearer $MAGENTOS_TOKEN" \
  'http://127.0.0.1:8080/v1/logs/stream?table=tasks'
```

A browser's `EventSource` cannot send an `Authorization` header, so read the stream with `fetch`, for example through [`@microsoft/fetch-event-source`](https://github.com/Azure/fetch-event-source), which also resends `Last-Event-ID` when it reconnects. A page on another origin must be [allowed](#browser-clients) too.

```js
import { fetchEventSource } from "@microsoft/fetch-event-source";

await fetchEventSource(`${apiUrl}/v1/logs/stream`, {
  headers: { Authorization: `Bearer ${token}` },
  onmessage(message) {
    // The opening frame, which carries only the start position, has no event.
    if (message.event !== "io.magentos.change_log.committed.v1") return;
    const commit = JSON.parse(message.data);
    // Update the views that show commit.entries.
  },
});
```

To keep this order, transactions that write the log commit one at a time. Each takes its position under a lock held until its commit completes, which is negligible at control-plane write rates.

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
Reading through a connection needs the operator token; agent tokens cannot.

### Opening an issue

`POST /v1/connections/{connection_id}/issues` opens an issue in the tracker,
for a task that will mirror it. It needs the operator token or an
administrator, and an `Idempotency-Key`:

```json
{"target": "acme/app", "title": "Speed up the login", "description": "It takes 4 seconds."}
```

`target` is where to open it, as `discover` names it (`owner/repo` on GitHub);
`title` holds 1 to 255 characters, `description` (optional) at most 65,536. It
answers `201` with the issue, in the shape of `issue` above; link it to a task
with that task's `external_link`. Magentos records the issue under the key
before answering, so a retry with the same key and body returns the same
issue instead of opening another; the same key with another body fails with
`409 IDEMPOTENCY_KEY_REUSED`. Two first attempts racing on one key may both
reach the tracker: send one at a time. The change is recorded as
`io.magentos.connection.issue_created.v1`. A tracker that cannot open issues
answers `422 UNSUPPORTED_OPERATION`.

```bash
magentos issues create --connection-id "$connection_id" --target acme/app \
  --title "Speed up the login" --description "It takes 4 seconds."
```

## Idempotent mutations

Every mutation requires an `Idempotency-Key` header of at most 255 characters: creating organizations, users, connections, projects, repositories, tasks, and agents; changing a repository's connection; next, claim, renew, release, and propose; tags, group members, agents and tokens, and deletes. A missing or oversized key returns `400 VALIDATION_FAILED`. Magentos stores successful responses for 24 hours. Completing an OAuth authorization is the exception: the authorization it consumes can be used once.

- Keys are scoped per operation (`projects.create`, `repositories.create`, `repositories.set_connection`, `tasks.create`, `tasks.next`, `tasks.claim`, `tasks.renew`, `tasks.release`, `changes.propose`, `agents.tokens.issue`, and so on), so the same key may be used for a project and a task without conflict.
- Keys are also scoped per caller: the operator, and each agent, has its own. An agent that reuses another agent's key runs a new command and never receives the other agent's stored response.
- A connection's credential is not part of the comparison, so that no digest of it is stored: reuse a key only to retry the same connection.
- Repeating the same operation, input, and key returns the original response and creates nothing new.
- Reusing a key with different input returns `409 IDEMPOTENCY_KEY_REUSED`.
- Concurrent requests with the same key are serialized; the later request receives the first request's result.
- Failed requests are rolled back and leave no record, so they can be retried with the same key.
- The `magentos-client` crate, and so the CLI and the console, also sends the key as `X-Request-Id` when it is at most 128 characters. The change log's `request_id` then names the key, so one user action can be traced from the client through its retries to the rows it changed.
- After 24 hours the key is discarded and the request runs again.

Each successful mutation also appends an audit event (for example `io.magentos.task.claimed.v1`) and its outbox rows in the same transaction.

Every identifier lives in the `io.magentos` namespace. Event types are named
`io.magentos.<aggregate>.<event>.v<n>`, outbox destinations
`io.magentos.<consumer>`, and resource names `mrn:io.magentos:<resource>:<uuid>`.
The database refuses event types and destinations outside the namespace.
Every event is queued for `io.magentos.event_bus`, which nothing consumes yet.
Events that the worker acts on are also queued for that worker's destination
(see [Worker](LOCAL_DEVELOPMENT.md#worker)).

### Reading the event history

The bus keeps events for `MAGENTOS_EVENT_RETENTION_DAYS` only. A service that
starts later, such as the analytics service, rebuilds what it missed from
`GET /v1/events`, operator and administrators only
(`io.magentos.events.export`):

```bash
curl -s "$MAGENTOS_API/v1/events?after=0&limit=500" -H "authorization: Bearer $TOKEN"
```

Events come oldest first, as the CloudEvents envelopes the bus carries, with
the same `id`, so a consumer reading both applies each once. `limit` defaults
to 500 and is lowered to 1000; `after` is 0 or a page's `next_after`, which is
also where to resume once `has_more` is `false`. A position is taken when an
event is recorded, before its transaction commits, so a page may miss an event
still committing behind a later one: read the bus as well, from before the
last page. The payloads of the typed events are published in
[docs/events](events/README.md).

## Organising the catalog

Every route here is operator-only and requires an `Idempotency-Key`.

**Renaming.** `PATCH` an organization, group, or connection with
`{"name": "..."}`; a project or repository takes `name` in its own `PATCH`. A
user's name is its account's display name, changed at the identity service
with `PATCH /identity/v1/users/{id}` and `{"display_name": "..."}`; display
names need not be unique. A
name is 1 to 200 printable characters. Organization names are unique,
as are a group's among its siblings, a connection's among its owner's, and a
repository's within its project; a taken name is `409 CONFLICT`. Each rename
emits `io.magentos.<aggregate>.renamed.v1` (project and repository renames
emit their `updated` event).

**Moving a group.** `POST /v1/groups/{group_id}/move` with
`{"parent_group_id": "<group>"}`, or `null` for the top of the organization.
The parent must be in the same organization (`404` otherwise), and a group
cannot move under itself or one of its descendants (`409`). Its subgroups and
members move with it. Emits `io.magentos.group.moved.v1`.

**Moving a project or a repository.** A project moves to another owner with
its repositories, tasks, agents, and the connections it owns; a repository
moves to another project with its tasks. What the new place may not use is
detached:

- a repository's connection that is neither the project's own nor its new
  owner's;
- a task's tracker link through such a connection;
- for a repository, a dependency between one of its tasks and a task that
  stays behind, since dependencies never cross projects.

Preview first, with nothing changed:

```bash
curl -s "$API/v1/projects/$PROJECT/move?organization_id=$ORG" -H "Authorization: Bearer $TOKEN"
curl -s "$API/v1/repositories/$REPO/move?project_id=$PROJECT" -H "Authorization: Bearer $TOKEN"
# {"blockers": [], "detached": [{"resource": "repository", "id": "...", "name": "web",
#   "loses": "its connection github-acme"}]}
```

`POST` the same path with `{"owner": {"owner_type": "organization", "owner_id":
"..."}}` or `{"project_id": "..."}`. While the move would detach anything, it
is `409 CONFLICT` unless the body also has `"force": true`; the answer is the
report of what was detached. Blockers cannot be forced: a repository does not
move while one of its tasks holds a live lease or has a change being
integrated, nor into a project with a repository of the same name. The move
emits `io.magentos.project.moved.v1` or `io.magentos.repository.moved.v1` with
what it detached.

The CLI is `magentos rename <resource> <id> <name>`, `magentos move group <id>
--parent-group-id <id>|--top`, `magentos move project <id>
--organization-id <id>|--user-id <id> [--preview|--force]`, `magentos move
repository <id> --project-id <id> [--preview|--force]`, and `magentos
repositories update --repository-id <id> [--name] [--git-remote-url]
[--default-ref] [--required-approvals] [--merge-method]`.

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
  "title": "Fix login", "description": "The form loses the password...", "priority": 5,
  "attempts": 1, "max_attempts": 3,
  "project_id": "...",
  "owner": {"owner_type": "organization", "owner_id": "..."},
  "repository": {
    "id": "...", "git_remote_url": "https://example.com/repo.git",
    "default_ref": "refs/heads/main", "connection_id": "..."
  },
  "lease": {
    "holder_id": "...", "epoch": 1, "expires_at": "...",
    "holder_harness": "opencode", "holder_model": "qwen3-coder-30b",
    "renewed_at": "..."
  },
  "external_link": null,
  "history": [
    {
      "change_id": "...", "lease_epoch": 1, "agent_model": "qwen3-coder-30b",
      "branch": "magentos/task-1", "result_sha": "b2...", "status": "rejected",
      "created_at": "...", "outcome": null,
      "failed_checks": [{"name": "test", "conclusion": "failure"}],
      "rejection_notes": ["keeps the old API"]
    }
  ]
}
```

`description` is what to do, in full (empty when the task has only a title),
and `priority` its urgency from -100 to 100, higher is more urgent: [`POST /v1/tasks/next`](#choosing-the-next-task) takes the highest first. Task lists carry both, but
only the first 280 characters of `description`, the last one `…` when it was
cut, so a page stays small; read the task for the whole text. `history` holds the changes proposed for the task, oldest first, so a new
attempt knows why the previous ones stopped: `status` (`stale` and `rejected`
did not land), the worker's `outcome`, the checks on the result commit that
completed without `success`, `neutral`, or `skipped`, and the notes of the
operators who rejected it. Leases that ended without a change leave no entry.
A task's detail also carries `requirements`, its requirement tags by key (see
[Tags](#tags)), which an agent cannot read through `/v1/tags`: a runner reserves
and enforces the capacities among them while the task runs.

Credential material is never returned. `lease` is `null` until the first claim;
after a release or expiry it still shows the last holder, with a past
`expires_at`. `holder_harness` and `holder_model` are the holder's
[profile](#agent-profile) as it was at the claim, or `null`. `renewed_at` is
when the holder last claimed or renewed the lease, `null` for leases older than
the field: the holder should have renewed once the last third of the time
between `renewed_at` and `expires_at` began, so a holder past it may have
stopped. `attempts` counts the claims made so far, out of `max_attempts`
(see [retry budget](#task-leases)). Task lists carry the same fields.

`POST /v1/tasks` fails with `404 NOT_FOUND` when the repository does not exist.

**Subtasks.** `parent_task_id` makes the new task a subtask of an open task of
the same repository, at most two levels below the root (`400` otherwise). A
task with subtasks that are not completed or cancelled is not claimable, and
completes (or is cancelled, when every subtask was) in the transaction that
finishes its last subtask; a failed subtask keeps it open for a person to
decide. `GET /v1/tasks?parent={task_id}` lists a task's subtasks, and a task
response carries its `parent_task_id`. Deleting a parent leaves its subtasks as
top-level tasks. The CLI flag is `tasks create --parent`.

New task kinds `design`, `plan`, and `orchestrate` are read-only like a
discussion; agents with the matching duty take them (see `docs/DUTIES.md`).
It accepts an optional `description` (at most 65,536 characters, the size of a
GitHub issue body), an optional `priority` (-100 to 100, default 0), and an
optional tracker link:

```json
{
  "repository_id": "...", "title": "Fix login", "base_sha": "...",
  "description": "The form loses the password after a failed attempt.", "priority": 5,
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

`assigned_agent_id` (optional) names the only agent that may take the task, as
when a person asks one agent for something from the console. It must be an
enabled agent of the repository's project, or the request fails with
`400 VALIDATION_FAILED`. That agent gets it before any other task, and its
signals wake it at once; another agent's claim fails with `409 CONFLICT`, and
the planner leaves the task alone. The task keeps waiting for its agent after a
release; deleting the agent frees it for anyone. Tasks carry
`assigned_agent_id` when one was named.

`environment` (optional) names the [environment](SECRETS.md) the task runs
with, instead of its repository's `agent_environment`. Agents receive only the
base layers when neither names one. An invalid name is
`400 VALIDATION_FAILED`.

`PATCH /v1/tasks/{task_id}` changes what a task asks for: any of `title`,
`description` (an empty string removes it), and `priority`, at least one. It is
operator-only, needs an `Idempotency-Key`, works in any state, and returns the
task with its `version` raised; an agent holding the task reads the new text at
its next `GET /v1/tasks/{task_id}`. Unknown fields, a blank title, or a value out
of bounds fail with `400 VALIDATION_FAILED`, an unknown task with `404 NOT_FOUND`.
The change log records it as `tasks.update`, and `io.magentos.task.updated.v1`
carries the task.

```bash
magentos tasks create --repository-id "$repository_id" --title "Fix login"   --base-sha "$base_sha" --description-file issue.md --priority 5
magentos tasks update --task-id "$task_id" --priority -10
```

`GET /v1/tasks` accepts `project_id`, `repository_id`, `status` (`ready`,
`claimed`, `running`, `blocked`, `change_proposed`, `completed`, `failed`,
`cancelled`), `tag`, and `limit` (default 50, maximum 200, zero is rejected).
Tasks are returned oldest first as `{"tasks": [...]}`. When more tasks match,
the response also carries `next_after`; pass it as `after` to read the next
page. Treat it as opaque: it names a place in the listing, so it stays valid
when tasks are created or deleted meanwhile, and a value the API did not send
returns `400 VALIDATION_FAILED`.

```bash
curl -sS "http://127.0.0.1:8080/v1/tasks?project_id=$project_id&limit=200" \
  -H "Authorization: Bearer $MAGENTOS_TOKEN"
# {"tasks": [...], "next_after": "2026-11-10T14:00:00.123456Z_0d6d3ecf-..."}
curl -sS "http://127.0.0.1:8080/v1/tasks?project_id=$project_id&limit=200&after=$next_after" \
  -H "Authorization: Bearer $MAGENTOS_TOKEN"
```
 Each task carries its current `lease`
(`holder_id`, `epoch`, `expires_at`, and so on), or `null` if it was never
claimed. A lease stays after release with its `expires_at` in the past, so
compare it with the task's `status` and the clock: a `claimed` or `running`
task whose lease expired is stuck until someone claims or releases it.

## Task leases

A lease gives one agent exclusive authority over a task. Every claim issues a
monotonic **fencing epoch**: `1` on the first claim, then one more for each
later claim. Operations that act on a lease must present the epoch they were
issued, and the server rejects any other epoch.

- **Claim.** The claimant is the agent of the token. Repeating the same task, agent, lease duration, and key returns the original lease response. An unexpired lease blocks every claimant, its holder included; the holder extends it with renew. An expired lease can be claimed by anyone, and the epoch increases.
- **Renew.** Extends the lease to now plus the requested duration. The epoch does not change. A stale epoch fails with `409 STALE_LEASE`; an expired lease fails with `409 CONFLICT` and cannot be revived. A caller that does not hold the lease also receives `409 CONFLICT`.
- **Release.** Returns the task to `ready` and expires the lease immediately. The epoch is kept, so the next claim continues the sequence. A holder whose lease lapsed but was not taken over may still release.
- **Operator release.** The operator may release any task's lease, such as one whose agent died, by presenting the lease's current `epoch` (read it from `GET /v1/tasks/{task_id}`). Another epoch fails with `409 STALE_LEASE`, so an operator acting on an old screen cannot release a lease someone claimed since; a task with no lease fails with `409 CONFLICT`. The change log records the operator as the actor, and `io.magentos.task.released.v1` carries `"released_by": "operator"` and the holder as `agent_id`.
- **Duration.** A project's `max_lease_seconds` caps every lease, claim and renewal alike: 300 unless the operator changed it, from 60 to 1800. A requested duration above it is clamped to it, not refused. `requested_lease_seconds` may be left out, which asks for the cap itself. Zero is rejected with `400 VALIDATION_FAILED`.
- **When to renew.** The claim and renew responses carry `max_lease_seconds`, the cap in force when the lease was granted, and `renew_before`, which is `expires_at` minus one third of the granted duration. A caller that can only act between slow steps, such as a local model that spends minutes on one generation, renews by that instant and does no arithmetic.
- **Placement.** `GET` and `PUT /v1/projects/{project_id}/placement-policy`
  (operators, `PUT` with an `Idempotency-Key`) read and set how the project's
  ready tasks are matched to runner slots: a strategy, weights, aging,
  exploration, and rules. Each different policy is a new `version`; the same
  one again returns the latest unchanged; a project that never set one
  answers the defaults as version 0. A value out of bounds is `400
  VALIDATION_FAILED`. `POST /v1/projects/{project_id}/placement/simulate`
  answers what the planner would reserve now under a policy to try, and
  writes nothing. See [PLACEMENT.md](PLACEMENT.md).
- **Skills.** Operators keep an organisation's skills at
  `/v1/organizations/{id}/skills` (`GET`, `POST`) and `/v1/skills/{id}` (`GET`,
  `PUT`, `DELETE`). A skill is a `SKILL.md` with `name` and `description` front
  matter, at most 64 KiB, and starts as a `draft`. `POST .../skills/import`
  reads one from a repository on a Git host, at the commit a branch points to
  now, into a draft that records where it came from. `GET /v1/skills/{id}/scan`
  lists what the scan finds; `POST /v1/skills/{id}/approve` with the
  `content_hash` that was read approves it unless the scan blocks it or it
  changed since; `PUT` makes it a draft again. `POST` and `DELETE`
  `/v1/skills/{id}/assignments` give it to, or take it off, a project,
  repository, or agent. `GET /v1/tasks/{id}/skills?lease_epoch=` is the
  agent's: the approved skills of its project, repository, and own, one per
  name, the most specific winning, never cached. See [SKILLS.md](SKILLS.md).
- **Instructions.** Operators keep an organisation's blocks of the system
  prompt at `/v1/organizations/{id}/instructions` (`GET`, `POST` with `name`,
  `description`, `body`) and `/v1/instructions/{id}` (`GET`, `PUT` with
  `description` and `body`, `DELETE`). A body is plain Markdown of at most
  16 KiB; the name is not unique in the organisation and never changes. It
  starts as a `draft`; `GET .../scan`, `POST .../approve` with the
  `content_hash` that was read, and a new body making it a draft again work
  as for skills. `POST /v1/instructions/{id}/assignments` with `scope`
  (`organization`, `project`, `repository`, `agent`), `scope_id`, and
  `locked` (only at the organisation) assigns, locks, or unlocks it; `DELETE
  .../assignments/{scope}/{scope_id}` takes it off. A lower block of a locked
  name, or a lock over lower ones, is `409 INSTRUCTION_LOCKED`; a second block
  of a name at a node, `409 INSTRUCTION_NAME_TAKEN`; a node over 32 blocks or
  32 KiB of preamble, `422 INSTRUCTIONS_TOO_LARGE`. `GET
  /v1/instructions/effective?scope=&scope_id=` answers what a node's tasks
  receive and where each block comes from. `GET
  /v1/tasks/{id}/instructions?lease_epoch=` is the agent's: the approved
  blocks in the order of delivery and their rendered size, never cached. All
  but the last need `io.magentos.catalog.manage`. See
  [INSTRUCTIONS.md](INSTRUCTIONS.md).
- **Guardrails.** `GET` and `PUT /v1/guardrails/{scope}/{id}` (`scope` is
  `organization`, `project`, or `repository`; operators, `PUT` with an
  `Idempotency-Key`) read and set the rules enforced on what agents may do.
  Each different document is a new `version`; the same one again returns the
  latest unchanged; a scope that never set any answers an empty set as version
  0. `POST /v1/guardrails/validate` reads a JSON or YAML document and answers
  `valid`, the error, and structural warnings (a bad document is an answer, not
  a `400`); `POST /v1/guardrails/simulate` judges a described change against
  the guardrails in force, or a `draft` in place of the scope's own, and writes
  nothing. A denial at proposal is `403 FORBIDDEN`. See
  [GUARDRAILS.md](GUARDRAILS.md).
- **Verification settings.** `GET` and `PUT /v1/verification/{scope}/{id}`
  (`scope` is `organization`, `project`, or `repository`; operators, `PUT`
  with an `Idempotency-Key`) read and set how many tests and reviews a change
  needs: `agent_reviewers`, `quorum`, `human_approvals`, `tests`, and
  `container_required`. Settings that no reviewers could satisfy are a `400`.
  Each different body is a new `version`; a scope that never set any answers
  the defaults (one operator approval, no tests) as version 0.
  `GET .../effective` answers the settings in force: a lower scope may only
  tighten what it inherits. `io.magentos.verification.settings_changed.v1` is
  emitted. See [VERIFICATION.md](VERIFICATION.md).
- **Access.** `GET /v1/access/capabilities` lists every capability;
  `POST /v1/access/can` answers whether a subject (the caller, or for an
  administrator another user or agent) may use a capability at a scope, and
  what decided. `GET` and `POST /v1/access/grants` and
  `DELETE /v1/access/grants/{grant_id}` list, make, and revoke grants (a grant
  never gives more than its granter holds; a grant to an agent ends).
  `POST /v1/access/requests` is an agent asking for a capability it lacks,
  `GET /v1/access/requests[/{id}]` reads them (an agent sees its own), and
  `POST /v1/access/requests/{id}/answer` approves, narrows, or denies.
  `GET` and `PUT /v1/access/delegation` read and switch whether agents may ask
  at a scope. Every mutation takes an `Idempotency-Key`. See
  [CAPABILITIES.md](CAPABILITIES.md) and [DELEGATION.md](DELEGATION.md).
  `io.magentos.access.grant_created.v1`, `grant_revoked.v1`,
  `request_created.v1`, `request_answered.v1`, and `delegation_changed.v1` are
  emitted.
- **Kits.** `GET /v1/kits/catalog` lists the language packs, presets, and tools;
  `POST /v1/kits/reload` (administrators) reads the operator's documents again;
  `GET` and `PUT /v1/kits/settings?scope=&id=` read and set a scope's kit
  settings (they may only narrow what the scopes above allow);
  `GET /v1/kits/layers` shows every scope's settings above one;
  `POST /v1/kits/profile` answers what a run in a repository would be and, with
  `check`, whether a command would be allowed. `POST` and `GET /v1/kits/images`
  request and list image builds; `POST /v1/kits/images/claim` and
  `/{image_id}/report` are an agent that may build claiming a build and
  reporting what it built. `io.magentos.kit.settings_changed.v1`,
  `image_requested.v1`, `image_claimed.v1`, and `image_reported.v1` are
  emitted. See [KITS.md](KITS.md) and [PACKS.md](PACKS.md).
- **Changing the cap.** `PATCH /v1/projects/{project_id}` with `{"max_lease_seconds": 900}` (and, to rename the project too, `"name"`) and an `Idempotency-Key`, with the operator token; an agent token gets `403`. The new cap applies to the next claim or renewal: a lease already granted keeps its expiry. `GET /v1/projects/{project_id}` and the project list show the value, and `io.magentos.project.updated.v1` is emitted. The CLI is `magentos projects update --project-id <id> --max-lease-seconds 900`.
- **Retry budget.** Each claim consumes one of the task's `max_attempts` (default 3). A task with no attempts left fails with `409 CONFLICT`. Release does not refund an attempt.
- **Dependencies.** A task that depends on a task not yet `completed` fails to be claimed with `409 CONFLICT` ("task waits on dependencies that have not completed"), and no attempt is used. See [Task dependencies](#task-dependencies).
- Lease expiry is evaluated with PostgreSQL time, not the API host clock.

```bash
curl -sS -X POST "http://127.0.0.1:8080/v1/tasks/$task_id/claim" \
  -H "Authorization: Bearer $agent_token" \
  -H 'content-type: application/json' \
  -H 'Idempotency-Key: claim-login-001' \
  --data '{"requested_lease_seconds": 120}'

curl -sS -X POST "http://127.0.0.1:8080/v1/tasks/$task_id/renew" \
  -H "Authorization: Bearer $agent_token" \
  -H 'content-type: application/json' \
  -H 'Idempotency-Key: renew-login-001' \
  --data '{"lease_epoch": 1, "requested_lease_seconds": 120}'
```

The equivalent CLI commands are `tasks create|get|list|next|claim|renew|release`;
`release` with the operator token is the operator release.
Each mutation emits an audit event: `io.magentos.task.created.v1`,
`io.magentos.task.claimed.v1`, `io.magentos.task.lease_renewed.v1`, and
`io.magentos.task.released.v1`.

A lease that lapses, because its holder stopped renewing before it released or
proposed, is recorded once as `io.magentos.task.lease_expired.v1`: by the claim
that takes the task over, or within `MAGENTOS_WORKER_LEASE_SWEEP_SECONDS` by
the worker, whichever comes first. Every attempt thus opens with `claimed` and
closes with `released`, `lease_expired`, or the end of its change
(`completed`, `failed`, or `requeued` with `requeued_by: "change"`), all
naming its `lease_epoch`; when two close one attempt (a holder may still
release a lease that lapsed), the first one counts. The payloads of these
events are typed in `magentos_contracts::task_events`.

### Choosing the next task

`POST /v1/tasks/next` lets the server pick: in one transaction it chooses the
best eligible task of the agent's project and claims it. It needs an agent
token and an `Idempotency-Key`; the body may only carry
`requested_lease_seconds`, as for a claim, and two filters, because a claim
spends one of the task's attempts and a caller should never claim a task it
cannot do:

- `repository_id` limits the choice to one repository of the project;
- `proxied_repositories_only` limits it to the repositories the
  [Git proxy](GIT_PROXY.md) can serve, those with a connection and an HTTP
  remote. A runner, which clones through the proxy, sends it.

The `repositories` of the offer of the agent's runner host limit the choice too
(see [Placement](PLACEMENT.md#the-runners-offer)). A task is eligible when:

1. its status is `ready`, or `claimed` with a lease that expired;
2. every task it depends on is `completed`;
3. it has attempts left (`attempts < max_attempts`);
4. what the agent and its runner host offer meets its requirements, free
   capacity included (see [Tags](#tags));
5. the [planner](PLACEMENT.md#the-planner) has not reserved it for another
   agent, or that reservation lapsed;
6. it is not [assigned](#tasks-and-the-authority-chain) to another agent.

Storage reads the candidates in that order with the other rules in SQL, and
the domain's `requirements_met` decides the fourth for each.

The tasks assigned to the agent come first, then those reserved for it,
highest `priority` first. Then,
among the other eligible tasks, it takes the highest `priority`, then the
oldest, then the lowest ID, so old tasks of equal priority are not starved. Rows another
transaction is claiming are skipped (`FOR UPDATE SKIP LOCKED`): concurrent
agents never receive the same task, and never wait on each other. The chosen
task still passes every check of a claim.

```bash
curl -sS -X POST "http://127.0.0.1:8080/v1/tasks/next" \
  -H "Authorization: Bearer $agent_token" \
  -H 'content-type: application/json' \
  -H 'Idempotency-Key: next-001' \
  --data '{}'
# {"claimed": {"lease": {"task_id": "...", "status": "claimed", "lease_epoch": 1,
#   "expires_at": "...", "max_lease_seconds": 300, "renew_before": "..."},
#   "task": {"id": "...", "title": "Fix login", "description": "...", "history": [], ...}}}
```

`claimed.lease` is the claim response and `claimed.task` the task as
`GET /v1/tasks/{task_id}` returns it, with its repository and attempt
`history`. When no task is eligible the answer is `200` with
`{"claimed": null}`: wait, then ask again with a new key. That outcome is
stored under the key like any other, so a retry with the same key answers
`null` again even if a task became ready meanwhile. A replay returns the same
lease, with the task read again. The claim emits `io.magentos.task.claimed.v1`.
The CLI is `magentos tasks next [--lease-seconds N] [--repository-id ID]`.

## Attempt reports

`POST /v1/tasks/{task_id}/reports` is how the holder of a lease says what its
attempt is doing, so people can watch it. Only agents call it, and only for
the lease they hold, or held until less than a minute ago.

```json
{
  "lease_epoch": 3,
  "activity": { "phase": "harness", "round": 0, "input_tokens": 1200, "output_tokens": 300 },
  "lines": [{ "seq": 1, "source": "harness", "text": "…", "at": "2026-12-08T10:00:00Z" }]
}
```

It takes **no** `Idempotency-Key`: the runner numbers the lines, and a number
is stored once per attempt, so repeating a request adds nothing. A report
holds at most 500 lines and 256 KiB, a line at most 8 KiB, and an attempt
10 MiB; `truncated: true` in the answer says the attempt is full. This data is
reported, not proven, is not in the change log, and is deleted after the
retention (see [the decision](adr/0007-live-attempt-data-over-sse-and-post.md)).

## Watching attempts

| Request | Answer |
|---|---|
| `GET /v1/tasks/{task_id}/output?epoch=&after=&limit=` | A page of an attempt's output; the latest attempt without `epoch` |
| `GET /v1/tasks/{task_id}/output/stream?epoch=&after=` | The same as server-sent events `io.magentos.attempt.output.v1`, then every later line |
| `GET /v1/attempts` | What the attempts reporting in the last minute are doing |
| `GET /v1/attempts/stream` | `io.magentos.attempt.activity.v1`: that list, again whenever it changes |

A user watches the work of agents no one owns in the projects where they hold
`io.magentos.attempt.watch`: those they own, and those of a role binding;
the operator and administrators everywhere. The work of an agent someone
owns is theirs: others list it only with `io.magentos.agent.read_any` and
read its output only with `io.magentos.attempt.watch_any` (see [Agents of
one's own](AUTHORIZATION.md#agents-of-ones-own)). Agents watch nothing. Output event
IDs are `<epoch>:<line>`, so a client that reconnects with `Last-Event-ID`
misses nothing; without `epoch` the stream moves on to later attempts. The API
ends each stream after five minutes, so access is checked again: reconnect.

```bash
magentos tasks tail --task-id <id>
magentos runner-hosts watch
```

## Signals and agent commands

`GET /v1/agents/me/signals` (agents only) sends
`io.magentos.agent.signals.v1` at once and whenever it changes:

```json
{ "held": [{ "task_id": "…", "lease_epoch": 3 }], "ready_revision": "9e1…", "draining": false }
```

`ready_revision` changes when the ready tasks of the agent's project, or its
reservations, change, and is `null` when there are none. These are hints:
claiming and renewing keep every rule. The stream ends after five minutes.

| Request | Body | Answer |
|---|---|---|
| `POST /v1/agents/{agent_id}/commands` | `{"command": "drain"}` or `"resume"` | `{"agent_id": "…", "draining": true}` |
| `GET /v1/agent-drains` | | `{"agents": ["…"]}` |

The command takes an `Idempotency-Key`. It needs `io.magentos.agent.stop` on
the agent's project or, for an agent someone owns, its owner or
`io.magentos.agent.stop_any` there: administrators hold it. The list of
drains holds the agents the caller sees, as `GET /v1/attempts` does.

## Messages to an attempt

| Request | Body | Answer |
|---|---|---|
| `POST /v1/tasks/{task_id}/messages` | `{"lease_epoch": 3, "body": "…"}` | 201 with the message |
| `GET /v1/tasks/{task_id}/messages` | | `{"messages": [...]}`, the latest 100, oldest first |

Whoever holds `io.magentos.attempt.steer` on the task's project may send (an
`Idempotency-Key` is required); agents may not. When someone owns the agent
of the task's latest attempt, only they may, and whoever holds
`io.magentos.attempt.steer_any` there; reading needs
`io.magentos.attempt.watch_any` the same way ([Agents of one's
own](AUTHORIZATION.md#agents-of-ones-own)). `lease_epoch` must name the task's live lease, so a message
cannot reach a later agent (`STALE_LEASE`). A body holds 1 to 4000
characters; put no credential in it, since it is stored and shown. `state` is
`queued`, `delivered`, or `undelivered` when the attempt ended first.

## Task dependencies

A task may wait on other tasks of its project: agents cannot claim it until
every task it depends on is `completed`. The operator arranges them:

| Method | Path | Purpose |
|---|---|---|
| `PUT` | `/v1/tasks/{task_id}/dependencies/{depends_on_task_id}` | Make the task wait on another |
| `DELETE` | `/v1/tasks/{task_id}/dependencies/{depends_on_task_id}` | Stop it waiting |
| `GET` | `/v1/dependencies?project_id=&repository_id=` | The dependencies in scope, with every task they name |

Both mutations require an `Idempotency-Key` and answer with the dependency,
`{"task_id": "...", "depends_on_task_id": "..."}`. Adding one that exists
changes nothing. A dependency that would make tasks wait on each other,
directly or through others, and one between two projects are
`409 CONFLICT`; removing one that does not exist is `404 NOT_FOUND`. They
emit `io.magentos.task.dependency_added.v1` and `.dependency_removed.v1` on
the waiting task. The listing returns up to 1000 dependencies as
`{"dependencies": [...], "tasks": [...]}`, the tasks in the task format. All
three need the operator token (`io.magentos.task.create`).

```bash
magentos tasks depend --task-id "$api" --on "$schema"
magentos tasks dependencies --project-id "$project_id"
magentos tasks undepend --task-id "$api" --on "$schema"
```

## Proposing a change

An agent that holds a task's lease publishes its result by pushing a branch and
proposing it. A change is the immutable pair of the task's `base_sha` and the
`result_sha` the branch points at. Only its `status` moves after it is
proposed.

```bash
MAGENTOS_TOKEN="$agent_token" magentos changes propose --task-id "$task_id" \
  --lease-epoch 1 --result-sha "$result_sha" --branch magentos/task-1
magentos changes get --change-id "$change_id"
magentos changes list --task-id "$task_id"
```

```json
{
  "lease_epoch": 1,
  "result_sha": "b2c1...",
  "branch": "magentos/task-1"
}
```

`result_sha` is a full SHA-1 or SHA-256 object ID, stored in lower case.
`branch` is a short branch name without `refs/heads/`. It may not start with
`-` or `refs/`, and it follows the core rules of `git check-ref-format` (no
spaces, `..`, `@{`, `//`, trailing `.` or `/`, or `.lock` suffix). A malformed
value returns `400 VALIDATION_FAILED`. The branch of a task lease is
`magentos/<task_id>-e<lease_epoch>`, the only one the [Git proxy](GIT_PROXY.md)
accepts. A branch of that form naming another task or another epoch is refused
with `400 VALIDATION_FAILED`, since only the holder of that lease writes it.
Other names are still accepted.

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

`GET /v1/changes?task_id=` lists every change of a task, oldest first, including
stale and rejected ones, as `{"changes": [...]}`. It is how an agent recovers
from a lost answer: a retry under the same key replays the change, but a retry
under a new key gets `409 CONFLICT` because the task already moved on, and the
listing shows the change the first attempt created. A task of another project
returns `404 NOT_FOUND`.

Without `task_id`, the listing spans tasks: an agent sees its project's
changes, the operator every change. It accepts `project_id`, `repository_id`, `status`
(`proposed`, `validating`, `validated`, `integrated`, `stale`, `rejected`), and
`limit` (default 50, maximum 200, zero is rejected); one task's changes are all
returned unless `limit` is given. `GET /v1/changes?status=proposed` is the
review queue.

A change can be proposed only for a repository whose connection has a Git host
adapter; today that is `github`. A repository without a connection, or with a
connection of another provider, returns `422 UNSUPPORTED_OPERATION`: a result
that cannot be checked is not accepted. The connection's token needs read
access to the repository's contents. The branch is verified at the moment of
the proposal only.

Each proposal emits `io.magentos.change.proposed.v1` on the change and
`io.magentos.task.change_proposed.v1` on the task. The change event is also
queued for `io.magentos.integration`, where the worker integrates it (see
below). `DELETE` of a task, repository, project, organization, or user that has
changes requires `force`, which removes them.

## Integrating a change

The worker takes each proposed change through the repository's Git host. It
never pushes to the target branch itself: it opens a pull request, reads the
checks the host ran on the result, and merges only the result commit it read.

1. **Pull request.** The worker opens a pull request from the change's branch
   into the repository's `default_ref`, or adopts the open one for that branch.
   The change moves from `proposed` to `validating`.
2. **Evidence.** It records the latest run of each check on `result_sha`. One
   check that finishes without passing (`failure`, `timed_out`, `cancelled`,
   `action_required`, `stale`) rejects the change. While checks run, the
   worker looks again every 30 seconds; waiting does not use up the
   delivery's attempts. A result with no check at all passes once two minutes
   have gone by since the proposal. When every check passes (`success`,
   `neutral`, `skipped`), the change moves to `validated`.
3. **Approvals.** A validated change merges once it has the repository's
   `required_approvals`. An approval given during validation counts: the
   worker merges as soon as the evidence passes.
4. **Merge.** The worker merges with the repository's `merge_method`, pinned
   to `result_sha`: a branch that moved since is not merged. The change becomes
   `integrated` and its task `completed`.

A change ends early as `stale` when its branch moves, the host reports
conflicts, the host declines the merge (for example a protection rule that
wants the branch up to date), or the repository loses its connection. It ends
as `rejected` when a check fails, its pull request is closed, or an operator
rejects it. A pull request merged by hand on the host is recorded as
`integrated` when its checks passed and as `stale` otherwise. Either way, the
reason is kept as the change's `outcome`, the task's lease ends, and the task
goes back to `ready` while it has attempts left, or to `failed`.

Each step emits an event on the change: `io.magentos.change.validating.v1`,
`.validated.v1`, `.integrated.v1`, `.stale.v1`, or `.rejected.v1`. The task
emits `io.magentos.task.completed.v1`, `.requeued.v1`, or `.failed.v1`.

### Reading the integration

`GET /v1/changes/{change_id}/integration` returns where the change stands:

```json
{
  "change_id": "...", "status": "validated",
  "pull_request": {"number": 7, "url": "https://github.com/acme/app/pull/7", "target_branch": "main"},
  "checks": [{"name": "test", "commit_sha": "b2...", "app_slug": "github-actions",
              "status": "completed", "conclusion": "success", "completed_at": "...", "observed_at": "..."}],
  "reviews": [{"verdict": "approved", "user_id": null, "note": "read the diff", "created_at": "..."}],
  "required_approvals": 1, "merge_method": "merge", "merge_sha": null, "outcome": null
}
```

`GET /v1/changes/{change_id}/diff` asks the Git host to compare `base_sha` with
`result_sha` and returns the commits, oldest first, and the files they touch,
each with its unified `patch` when the host includes one. Nothing is stored,
and `truncated` is `true` when the host left files out. Agents may read both
for their own project's changes; another project's change is `404 NOT_FOUND`.

### Approving and rejecting

`POST /v1/changes/{change_id}/approve` and `POST /v1/changes/{change_id}/reject`
record an operator's verdict. Both require an `Idempotency-Key` and take an
optional note of up to 2000 characters:

```json
{ "note": "checked the migration on a copy of production" }
```

```bash
magentos changes approve --change-id "$change_id" --note "read the diff"
magentos changes reject --change-id "$change_id" --note "it deletes the tests"
```

An approval that completes the policy of an already validated change queues
`io.magentos.change.approved.v1` for the worker, which merges it. A rejection
ends the change at once. The acting user, when the token names one, is
recorded on the verdict. A change that already ended is `409 CONFLICT`. Both are operator
actions (`io.magentos.change.review`): agent tokens get `403 FORBIDDEN`.

## Stepping in

These routes are for operators; agent tokens get `403 FORBIDDEN`.

### Requeuing a task

A task ends `failed` once it used its attempts, and some tasks are `blocked`.
`POST /v1/tasks/{task_id}/requeue` sends one back to `ready` with more
attempts. It requires an `Idempotency-Key`:

```json
{ "extra_attempts": 1 }
```

```bash
magentos tasks requeue --task-id "$task_id" --extra-attempts 2
```

`extra_attempts` is 1 to 10. The task's `max_attempts` becomes the attempts it
already used plus `extra_attempts`, a lease left from its last attempt ends,
and the next claim starts a new epoch. Its branch and earlier changes are kept.
It answers with the task and emits `io.magentos.task.requeued.v1`. A task that
is not `failed` or `blocked` is `409 CONFLICT` (`io.magentos.task.requeue`).

### Interventions

An *intervention* is an operator stepping in where the agents and the worker
should have got on alone: releasing a lease, requeuing a task, or approving or
rejecting a change. `GET /v1/reports/interventions?days=14` counts them per
day in UTC, today included, against the changes merged, from the change log:

```json
{
  "days": [{"date": "2026-11-10", "interventions": 2, "integrated": 3}],
  "interventions": 9, "integrated": 12, "per_integrated": 0.75,
  "operations": [{"operation": "changes.approve", "count": 6}]
}
```

`days` is 1 to 90 and defaults to 14. One intervention is one transaction made
with an operator token, so the same request replayed counts once.
`per_integrated` is `null` while nothing was merged. `magentos report --days 30`
prints the same figures.

### Dead letters

The worker gives up on a delivery after its last attempt.
`GET /v1/dead-letters` lists them, newest first, up to 200:

```json
{"dead_letters": [{
  "id": "...", "mrn": "mrn:io.magentos:delivery:...",
  "destination": "io.magentos.integration",
  "event_type": "io.magentos.change.proposed.v1",
  "aggregate_type": "change", "aggregate_id": "...",
  "attempts": 8, "last_error": "git host unreachable", "dead_lettered_at": "..."
}]}
```

Once the cause is fixed, `POST /v1/dead-letters/{delivery_id}/retry` sends one
back to the worker with fresh attempts, due at once. It requires an
`Idempotency-Key` and answers with the delivery as it was. A delivery that is
not dead is `404 NOT_FOUND` (`io.magentos.delivery.manage`).

```bash
magentos dead-letters list
magentos dead-letters retry --delivery-id "$delivery_id"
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

| Code | Status | Meaning |
|---|---|---|
| `VALIDATION_FAILED` | 400 | Invalid input, an unknown field such as a leftover `agent_id`, or a missing or oversized idempotency key |
| `UNAUTHENTICATED` | 401 | No bearer token, a malformed `Authorization` header, or a token that is unknown, revoked, expired, or belongs to a disabled agent |
| `FORBIDDEN` | 403 | An agent token on an operator route, or the operator on a route that needs an agent |
| `NOT_FOUND` | 404 | The resource does not exist, or, for an agent token, belongs to another project |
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
