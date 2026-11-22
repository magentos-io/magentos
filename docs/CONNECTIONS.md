# Connections

## Status

The connection foundation is available. It provides principal and project
ownership, connection metadata, provider/authentication validation, encrypted
credential persistence, and repository-to-connection authorization.

GitHub supports three ways to connect an account: a browser flow with a
localhost callback (the command line), the same browser flow with a callback
on the API's own origin (the web console), and a device flow for a terminal
that cannot receive a redirect. The terminal console (`magentos tui`, view
`0`) offers both the device flow and the localhost browser flow. GitHub
connections can also read repositories and issues from the tracker (see
[Reading from trackers](API.md#reading-from-trackers)). GitLab and Jira
repository and issue reads, issue writes (create, comment, transition), GitLab
OAuth authorization callbacks, token refresh, and connection revocation are not
implemented yet.

Connection providers are resolved through a registry. GitHub, GitLab, Jira, and
generic Git are built-in adapters; future providers can register an adapter
with their provider kind and validation rules without changing the connection
table or its API shape. Provider-specific, non-secret settings are persisted in
`provider_config`; credentials remain separate and encrypted. Runtime-loaded
third-party plugins are intentionally not supported because they would weaken
deployment and secret-management controls.

## Resource model

Magentos resources have an internal UUID used for database relations and a
canonical external Magentos Resource Name (MRN):

```text
mrn:io.magentos:{resource}:{uuid}
```

For example:

```text
mrn:io.magentos:organization:0d6d3ecf-1ac0-49db-a22d-504d03e1bc44
```

The connection model has the following hierarchy:

```text
organization ─┐
              ├── project ── repository
user ─────────┘
```

- Organizations and users are top-level principals.
- A project has exactly one direct owner: one organization or one user.
- A repository belongs to exactly one project.
- A connection can be owned by a user, organization, or project.
- A repository may use a connection owned by its project or by the project's
  direct user or organization owner.
- A repository cannot use connections owned by unrelated projects, users, or
  organizations.

This is intentionally direct inheritance. Organization nesting, cross-project
grants, user membership, and arbitrary connection sharing are not part of the
current authorization model.

## Tasks and connections

Tasks reach their Git connection through the repository; a task stores no
connection or owner of its own:

```text
task ── repository ── project ── owner (organization or user)
            │
            └── connection (project, or the project's direct owner)
```

`GET /v1/tasks/{task_id}` returns this chain: the project, its owner, the
repository, and the repository's `connection_id`. It identifies which
connection serves the repository but never returns credential material.
Nothing hands a connection's credential to a runner; issuing scoped,
short-lived runner credentials from a connection is planned. Credentials a
task's checks need, such as a test database URL, are
[scoped secrets](SECRETS.md).

A task can also mirror a ticket in an external tracker through
`external_link`. The tracker connection follows the same rule as a repository
connection: it must be owned by the repository's project or by that project's
direct user or organization owner. The link stores the connection's provider
and a foreign key to the connection, so the connection cannot be removed while
tasks link to it. Magentos remains authoritative for execution state.

```bash
magentos tasks create   --repository-id "$repository_id"   --title "Fix login"   --base-sha "$base_sha"   --external-connection-id "$connection_id"   --external-id PROJ-1   --external-url https://tracker.example.com/PROJ-1
```

See [API conventions](API.md#tasks-and-the-authority-chain) for the response
shape and lease behavior.

## Authentication methods

| Provider | Supported connection methods | Current use |
|---|---|---|
| GitHub | OAuth, personal access token | Metadata and encrypted credential storage |
| GitLab | OAuth, personal access token | Metadata and encrypted credential storage |
| Jira (Cloud) | Personal access token (API token) | Metadata and encrypted credential storage |
| Generic Git | Public, HTTPS token, SSH key | Metadata and encrypted credential storage |

Validation rejects unsupported combinations. For example, GitHub SSH-key
connections, Jira OAuth connections, and generic-Git OAuth connections are
invalid.

### Provider `base_url`

GitHub (Enterprise Server), GitLab (self-hosted), and Jira accept a `base_url`
in `provider_config`. Because the control plane sends authenticated requests to
that host, it is validated when the connection is registered:

- it must use `https`;
- it must not embed credentials, a query string, or a fragment;
- it must not name `localhost`, `*.localhost`, `*.local`, `*.internal`, or a
  loopback, private, link-local (including cloud metadata), shared
  (`100.64.0.0/10`), or otherwise non-public IP address.

Jira requires `base_url` (the site, for example `https://acme.atlassian.net`)
and the account `email`; the API token is the connection credential:

```bash
printf '%s' "$JIRA_API_TOKEN" | magentos connections create \
  --name jira \
  --owner-type organization \
  --owner-id "$ORGANIZATION_ID" \
  --provider jira \
  --auth-method personal-access-token \
  --provider-config '{"base_url":"https://acme.atlassian.net","email":"dev@acme.test"}' \
  --credential-stdin
```

Registering a connection only validates its settings; it does not contact the
provider. Today only GitHub connections are read from; Jira and GitLab
connections are stored and validated but have no tracker adapter yet.

### Tracker calls and the host policy

When Magentos reads from a tracker it enforces the `base_url` rules again,
because stored configuration is not trusted to still satisfy them, and it
hardens the transport:

- redirects are never followed;
- connections time out (10 s to connect, 30 s in total) and responses are
  capped at 5 MiB;
- host names are resolved by a resolver that returns only publicly routable
  addresses, so a name that points at a private or metadata address cannot be
  reached, even if its DNS answer changes after registration.

For local development against a tracker on `localhost` or a private network,
start the API with `MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS=1` (or `true`). This
allows `http` and private hosts for connection validation and for tracker
calls, and the API logs a warning at startup. Never set it in a deployment
that accepts connections from untrusted owners.

The database accepts any provider key matching `^[a-z0-9_]{1,63}$`; which
providers are usable is decided by the adapters registered in the API.

`public` generic-Git connections must not include credential material. All
other methods require a non-empty credential. The stored credential is opaque
to the connection API; callers must supply the format expected by a future
provider or Git adapter.

## Creating resources

Create the owner principal first. The API returns both an internal `id` and an
MRN. The creation APIs currently use the UUID `id` for resource references.
A user is a person invited at the [identity service](IDENTITY.md#accounts);
the control plane learns of them from its events, within seconds.

```bash
magentos organizations create --name platform
magentos users create --email quentin@example.com --name Quentin
```

Create a project with exactly one owner:

```bash
magentos projects create \
  --name agent-control-plane \
  --owner-type organization \
  --owner-id "$ORGANIZATION_ID"
```

Use `--owner-type user` to create a user-owned project instead.

Register a public generic-Git connection:

```bash
magentos connections create \
  --name public-origin \
  --owner-type project \
  --owner-id "$PROJECT_ID" \
  --provider generic-git \
  --auth-method public
```

Register a GitHub personal access token without placing it in shell history:

```bash
printf '%s' "$GITHUB_TOKEN" | magentos connections create \
  --name github-engineering \
  --owner-type organization \
  --owner-id "$ORGANIZATION_ID" \
  --provider github \
  --auth-method personal-access-token \
  --credential-stdin
```

The CLI accepts any registered lower-snake-case provider key through
`--provider`, plus non-secret provider configuration through
`--provider-config`. For example:

```bash
magentos connections create \
  --name custom-service \
  --owner-type project \
  --owner-id "$PROJECT_ID" \
  --provider custom_service \
  --provider-config '{"base_url":"https://git.example.test"}' \
  --auth-method personal-access-token \
  --credential-stdin
```

This command succeeds only after the control-plane deployment registers a
`custom_service` adapter that accepts the supplied authentication method and
configuration.

For an SSH private key, pipe the key from a protected file descriptor or
secret-management command:

```bash
cat ~/.ssh/magentos_deploy_key | magentos connections create \
  --name deployment-key \
  --owner-type project \
  --owner-id "$PROJECT_ID" \
  --provider generic-git \
  --auth-method ssh-key \
  --credential-stdin
```

Avoid passing tokens or private keys in command arguments, configuration files,
logs, CI output, or repository remote URLs.

A token is a single word. The CLI strips the whitespace around a token read with
`--credential-stdin`, including the line break that PowerShell appends to every
piped string (a private key is left exactly as read). The API rejects a token
credential that contains spaces, line breaks, or control characters with
`400 VALIDATION_FAILED`, because such a token cannot be sent in an HTTP header.
A connection stored before this check with a line break in its token fails every
provider call with a message asking you to reconnect it; delete it and create it
again.

On Windows, read the token without echoing it and pipe it in:

```powershell
$secure = Read-Host "Token" -AsSecureString
$token  = [Runtime.InteropServices.Marshal]::PtrToStringAuto(
  [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure))
$token | magentos connections create --name github --owner-type organization `
  --owner-id $ORGANIZATION_ID --provider github `
  --auth-method personal-access-token --credential-stdin
```

Register a repository with an authorized connection:

```bash
magentos repositories create \
  --project-id "$PROJECT_ID" \
  --name magentos \
  --git-remote-url https://github.com/magentos-io/magentos.git \
  --connection-id "$CONNECTION_ID"
```

The server rejects a `connection_id` that is not owned by the project or by its
direct owner.

To replace a repository's connection later, for example when rotating to a
token with narrower permissions, re-point the repository, then delete the old
connection:

```bash
magentos repositories set-connection \
  --repository-id "$REPOSITORY_ID" \
  --connection-id "$NEW_CONNECTION_ID"
```

The same ownership rule applies (see
[API conventions](API.md#changing-a-repositorys-connection)).

## HTTP API

All endpoints are under `/v1` and use JSON. They need the operator token and
an `Idempotency-Key` (see [Authentication](API.md#authentication)).

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/organizations` | Create an organization |
| `POST` | `/users` | Create a user |
| `POST` | `/projects` | Create a user- or organization-owned project |
| `POST` | `/connections` | Create a connection and optionally encrypt a credential |
| `POST` | `/repositories` | Create a repository, optionally linked to a connection |
| `PUT` | `/repositories/{repository_id}/connection` | Change or detach the repository's connection |

Create an organization:

```bash
curl -sS -X POST http://127.0.0.1:8080/v1/organizations \
  -H "Authorization: Bearer $MAGENTOS_OPERATOR_TOKEN" \
  -H 'Idempotency-Key: create-platform' \
  -H 'content-type: application/json' \
  --data '{"name":"platform"}'
```

Create an organization-owned project:

```bash
curl -sS -X POST http://127.0.0.1:8080/v1/projects \
  -H "Authorization: Bearer $MAGENTOS_OPERATOR_TOKEN" \
  -H 'Idempotency-Key: create-agent-control-plane' \
  -H 'content-type: application/json' \
  --data '{
    "name": "agent-control-plane",
    "owner": {
      "owner_type": "organization",
      "owner_id": "00000000-0000-4000-8000-000000000001"
    }
  }'
```

Create a generic HTTPS-token connection:

```bash
curl -sS -X POST http://127.0.0.1:8080/v1/connections \
  -H "Authorization: Bearer $MAGENTOS_OPERATOR_TOKEN" \
  -H 'Idempotency-Key: create-internal-git' \
  -H 'content-type: application/json' \
  --data '{
    "name": "internal-git",
    "owner": {
      "owner_type": "project",
      "owner_id": "00000000-0000-4000-8000-000000000002"
    },
    "provider": "generic_git",
    "auth_method": "https_token",
    "credential": "supply-this-only-over-TLS"
  }'
```

The last example demonstrates the wire format only. Prefer the CLI
`--credential-stdin` path or a trusted API client that obtains the credential
directly from secret management. Never record request bodies containing
credentials.

Connection responses omit credential material:

```json
{
  "id": "00000000-0000-4000-8000-000000000003",
  "mrn": "mrn:io.magentos:connection:00000000-0000-4000-8000-000000000003",
  "owner": {
    "owner_type": "project",
    "owner_id": "00000000-0000-4000-8000-000000000002"
  },
  "provider": "generic_git",
  "auth_method": "https_token",
  "name": "internal-git",
  "status": "active",
  "created_at": "2026-11-02T20:00:00Z"
}
```

## Credential encryption

The API requires these deployment variables:

| Variable | Required | Meaning |
|---|---|---|
| `MAGENTOS_SECRET_KEY` | Yes | Base64-encoded, 32-byte root key |
| `MAGENTOS_SECRET_KEY_VERSION` | No | Identifier persisted with new secrets; defaults to `v1` |

Generate a local development key:

```bash
export MAGENTOS_SECRET_KEY="$(openssl rand -base64 32)"
export MAGENTOS_SECRET_KEY_VERSION=v1
```

Each credential is encrypted with a new random data-encryption key using
AES-256-GCM. Magentos then encrypts that data key with the configured root key
and persists the ciphertext, both nonces, the wrapped key, algorithm, and key
version. The root key itself is never stored in PostgreSQL.

The current key version is recorded for rotation planning, but automatic
re-wrapping and multi-key decryption are not implemented. Do not rotate or
discard the configured root key until a migration path has been implemented and
all existing secrets have been re-encrypted. Back up the key through approved
deployment secret management; a database backup alone cannot recover
credentials.

## Deployment and operations

### Startup

The API exits on startup if `MAGENTOS_SECRET_KEY` is absent, invalid base64, or
does not decode to exactly 32 bytes, or if `MAGENTOS_OPERATOR_TOKEN` is absent or
shorter than 32 characters. Docker Compose receives both from the host
environment or `.env`:

```bash
export MAGENTOS_SECRET_KEY="$(openssl rand -base64 32)"
export MAGENTOS_OPERATOR_TOKEN="$(openssl rand -base64 32)"
docker compose up --build
```

Validate the rendered Compose configuration with the variables set:

```bash
docker compose config --quiet
```

Unlike the secret key, the operator token can be rotated at any time: restart
the API with a new value and give it to the operators.

### Backup and recovery

Back up PostgreSQL and the corresponding root key using independent protected
systems. Recovery requires both:

1. The database, including `encrypted_secrets` and `connections`.
2. The exact root key version that encrypted each saved credential.

Treat loss of the root key as credential loss. Delete/replace the affected
connections once deletion and rotation endpoints are implemented.

### Logging and incident response

- Never enable request-body logging for connection endpoints.
- Treat tokens, SSH keys, authorization codes, and OAuth state as secrets.
- Redact connection-create request bodies from application, proxy, tracing,
  audit, and CI logs.
- If a credential is exposed, revoke it at GitHub, GitLab, or the Git server
  immediately. The current API has no connection-revocation endpoint.
- Rotate the deployment root key only through a planned migration; changing it
  now makes previously persisted credentials unreadable.

## Provider setup guidance

### GitHub

Register a GitHub OAuth App with this exact callback URL:

```text
http://127.0.0.1:50209/callback
```

Configure the API with the app credentials and configuration-driven scopes:

```bash
MAGENTOS_OAUTH_GITHUB_CLIENT_ID=...
MAGENTOS_OAUTH_GITHUB_CLIENT_SECRET=...
MAGENTOS_OAUTH_GITHUB_AUTHORIZATION_URL=https://github.com/login/oauth/authorize
MAGENTOS_OAUTH_GITHUB_TOKEN_URL=https://github.com/login/oauth/access_token
MAGENTOS_OAUTH_GITHUB_SCOPES=repo
MAGENTOS_OAUTH_GITHUB_REDIRECT_URI=http://127.0.0.1:50209/callback
```

Database provider configuration overrides these environment values. Its client
secret must reference an encrypted secret; until a protected provider-config
administration API exists, provision database overrides through trusted
deployment tooling rather than an unauthenticated control-plane endpoint.

Start the browser login:

```bash
magentos connections oauth \
  --name github \
  --owner-type organization \
  --owner-id "$ORGANIZATION_ID" \
  --provider github
```

The CLI starts a one-time listener on `127.0.0.1:50209`, opens and prints the
authorization URL, accepts the callback once, then submits the authorization
code to the API. The API performs the token exchange and stores the access
token encrypted. The token is never printed by the CLI. The terminal console's
`C` runs the same flow, with the same listener, from its Connections view; it
needs the port free, so only one of them can wait for GitHub at a time.

#### Web console

The command line's callback is a localhost listener and the web console's is a
page of the API's own origin, such as `https://magentos.example.com/oauth/callback`,
so the two flows have separate settings. GitHub lets one OAuth App list up to
ten redirect URIs: register both on the same app and give the web settings the
same client ID and secret as the command line's. A provider whose app accepts
a single callback needs a second app instead. Set:

```bash
MAGENTOS_OAUTH_GITHUB_WEB_CLIENT_ID=...
MAGENTOS_OAUTH_GITHUB_WEB_CLIENT_SECRET=...
MAGENTOS_OAUTH_GITHUB_WEB_REDIRECT_URI=https://magentos.example.com/oauth/callback
```

The endpoints and scopes default to the command line's app, so only these three
are required. In the database the settings are keyed `github_web`. The request
that starts the flow names its client (`"client": "web"`; the command line when
absent), and the API repeats that client's redirect URI when it exchanges the
code, which the provider requires to match.

#### Device flow

A terminal that cannot receive a redirect, such as the console over SSH, asks
the API for a device authorization: `magentos init`, and `c` in the terminal
console. The API gets a code from GitHub and returns what the operator must
do: open a page, on any device, and type a short code. The client then polls
until the operator agrees.

```text
POST /v1/connections/oauth/device       -> {id, user_code, verification_uri, expires_in, interval}
POST /v1/connections/oauth/device/poll  -> {status: pending | slow_down | completed, interval, connection}
```

It uses the command line's OAuth App, which must have **Device Flow** enabled
in its settings (GitHub answers `device_flow_disabled` otherwise, and the API
says so). It needs no redirect and sends no client secret. The provider's
device code stays on the API, encrypted, and the console only holds the `id`.

- **Polling.** A poll earlier than `interval` is answered `pending` without
  asking GitHub, so an eager client cannot get the app throttled. A `slow_down`
  from GitHub lengthens the interval, never past a minute.
- **One connection.** The poll that completes claims the authorization by
  deleting it, in the same transaction that creates the connection, so two
  polls that both obtained a token still make one connection.
- **Failure.** A refused or expired code, or a code that can never succeed, is
  `400 VALIDATION_FAILED` with the reason, and the authorization is removed.
- **Where it starts.** `MAGENTOS_OAUTH_GITHUB_DEVICE_CODE_URL` names the
  endpoint. Without it, a provider whose authorization URL ends in
  `/login/oauth/authorize`, as GitHub's and GitHub Enterprise Server's do, has
  it at `/login/device/code` beside it.

#### Scopes

`MAGENTOS_OAUTH_GITHUB_SCOPES` decides what the stored token may do. With an
OAuth App, `repo` is the only scope that reads private repositories, and it
also lets the token write to every repository the account can reach.
`public_repo` limits it to public ones. The token stays encrypted on the API
and never reaches a browser, a console, or an agent, but it is as broad as its
scope. When that is too much, register a fine-grained personal access token
limited to the repositories the connection serves (see below); a GitHub App
would narrow it further and is not supported yet.

All OAuth routes are operator-only. Whoever holds the operator token can use
any connection, so a connection made by OAuth is the identity of the account
that agreed, shared by every operator.

Use a fine-grained personal access token with the narrowest repository
permissions required by the future operation when OAuth cannot be used.

To [propose changes](API.md#proposing-a-change), a repository's connection needs
`Contents: Read-only` on that repository (GitHub adds `Metadata: Read-only` on
its own), and nothing else. Select only the repositories the connection serves.
When the repository belongs to an organization, set the token's resource owner to
that organization; an organization that requires approval of fine-grained tokens
keeps the token unusable until an owner approves it. Listing what a token can
reach with `magentos connections discover` shows whether it is broader than
intended: a token limited to one repository lists only that repository.

### GitLab

Use a project or group access token scoped to the intended repositories. Keep
the role and API scopes as narrow as possible. For future issue operations,
avoid granting broad administration or write scopes unless required.

OAuth application setup and refresh-token processing are pending. Use a
personal, project, or group access token only through the supported
`personal_access_token` connection method until that work lands.

### Generic Git

Use `public` for unauthenticated remotes. For private remotes, prefer
read-only HTTPS tokens or narrowly scoped deploy keys. Generic-Git connections
do not provide GitHub/GitLab issue capabilities.

## Roadmap

The next connection-manager milestones are:

1. Refresh, reconnect-required, revoke, and rotation lifecycle handling.
2. GitHub/GitLab/Jira adapters for repository discovery and normalized issue
   operations. GitHub reads are done; GitLab and Jira reads, importing an issue
   as a task, and asynchronous issue writes through a worker are next.
3. Connection list/get/revoke APIs and corresponding CLI commands.
4. Caller-to-owner authorization for operators. Request authentication exists
   (operator and project-scoped agent tokens), but every operator may still use
   every connection; OIDC and per-user permissions are deferred.
5. Durable idempotency records for OAuth completion, which today relies on its
   one-time authorization instead.
