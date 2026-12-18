# Scoped secrets

Agents often need credentials to run a repository's tests: a test database
URL, a sandbox API key. Operators set them in Magentos, on an organisation, a
user, or a project, and the runner working on a task receives them as
environment variables. Nobody needs an account on the vault, and no value is
committed to `.magentos.toml`.

```text
operator ──PUT /v1/projects/{id}/secrets/{name}──► magentos-api ──► OpenBao (value)
                                                        │
                                                        └──► PostgreSQL (name, exposure, version)

magentos run ──GET /v1/tasks/{id}/secrets?lease_epoch=N──► magentos-api ──► OpenBao
     │
     ├── every check of .magentos.toml: all of the task's secrets
     └── the harness: only those exposed to it
```

## Where things live

- **Values** live only in OpenBao, in a KV version 2 mount (`magentos` by
  default), one entry per secret at
  `{organizations|users|projects|repositories}/<uuid>/<NAME>`. Only the API holds vault
  credentials.
- **Metadata** lives in PostgreSQL, table `secrets`: the scope, the name, the
  exposure, the vault version, and timestamps. Listings, authorization, and
  the change log use it. No value, and no digest of one, is ever stored in
  PostgreSQL, idempotency records included.
- Every fetch is recorded in `secret_reads` (task, agent, lease epoch, names),
  so the change log shows who read which secrets.

## Scopes and precedence

A task receives the secrets of its **repository**, its **project**, and the
project's **owner**: its organisation, or its user for a user-owned project.
When several define a name, the narrower scope wins: repository, then project,
then owner. This is the same direct inheritance connections follow. Moving a
project to another owner changes what its next tasks receive; nothing needs
migrating.

### Environments

A secret may belong to a named **environment** such as `test` or `staging`
(`--environment test`, or `?environment=test` on the routes). One without an
environment is part of its scope's **base layer**, which every environment
includes. A task runs with one environment: its own, else its repository's
`agent_environment`, else none, and receives, last wins: owner base, project
base, repository base, owner environment, project environment, repository
environment (ADR 0017).

An environment is delivered to agents only when its **agent access** allows
it. Creating one gives agents no access, so a secret put in `production` never
reaches a runner until an operator chooses `read` or `read_write` for secrets.
Every change to an environment's secrets raises its revision. In the vault, an
environment's values sit at `{scope}/<uuid>/env/<environment>/<NAME>`; base
layer paths do not change.

### Variables and environment settings

A **variable** is a value that is not secret, such as `RUST_LOG`. It lives in
PostgreSQL with its value, follows the same scopes, environments, and name
rules as secrets, and defaults to `harness` exposure:

```text
PUT    /v1/{organizations|users|projects|repositories}/{id}/variables/{NAME}?environment=test
GET    /v1/{...}/{id}/variables
PUT    /v1/{...}/{id}/environments/{name}      description, agent_variables, agent_secrets
GET    /v1/{...}/{id}/environments
DELETE /v1/{...}/{id}/environments/{name}      with its variables and secrets
```

An environment's `agent_variables` is `none`, `read`, or `read_write`, and its
`agent_secrets` is `none`, `read`, `write`, or `read_write`; both default to
`none`. A **write-only** secret may be proposed by an agent but is never
delivered to one. The permission `io.magentos.environment.manage` guards all of these routes,
separately from `io.magentos.secret.manage`, which guards the secrets; both are
listed only when the API has a secret store, and administrators hold both.

```bash
magentos environments put test --repository <repository-id> \
  --description "Integration database" --agent-variables read --agent-secrets read
magentos variables set RUST_LOG --repository <repository-id> --environment test --value debug
magentos environments list --repository <repository-id>
magentos environments delete test --repository <repository-id>
```

The agent holding a task's lease reads everything it receives in one call,
`GET /v1/tasks/{id}/environment?lease_epoch=N`: the environment it runs with,
its variables, and its secrets with their values. Choose a repository's environment with
`magentos repositories update --repository-id <id> --agent-environment test`
(an empty value clears it), or one task's with `magentos tasks create --environment test`. Without a vault it still
serves the variables. `GET /v1/tasks/{id}/secrets` stays for older runners.

### History and rollback

Every change to an environment's settings, its variables, or the list of its
secrets makes a **revision**, written by a database trigger in the same
transaction as the change, so no route can skip it. A revision holds the
settings, the variables with their values, and the secrets by name, exposure,
and version, never a value.

```text
GET  /v1/{scope}/{id}/environments/{name}/history              newest first
GET  /v1/{scope}/{id}/environments/{name}/history/{revision}   what it held
POST /v1/{scope}/{id}/environments/{name}/rollback             {"revision": 3}
```

```bash
magentos environments history test --project <project-id>
magentos environments show test --project <project-id> --revision 3
magentos environments rollback test --project <project-id> --revision 3
```

A rollback restores the settings and variables of that revision as a **new**
revision; history is never rewritten. Secrets are not restored, because their
values live in the vault and the history never held one. Deleting an
environment deletes its history.

### Changes agents propose

An environment that lets agents write (`agent_variables: read_write`, or
`agent_secrets: write` / `read_write`) lets the agent holding a task's lease
**propose** an edit, never make one. Nothing changes until a person approves.

```text
POST /v1/tasks/{id}/environment/changes     agent: {"lease_epoch": 3, "kind": "set_variable", "name": "RUST_LOG", "value": "trace", "note": "…"}
GET  /v1/{scope}/{id}/environment-changes?pending=true
POST /v1/environment-changes/{id}/approve   applies it as a new revision
POST /v1/environment-changes/{id}/reject
```

`kind` is `set_variable`, `delete_variable`, or `request_secret`. A secret is
asked for by name only: an agent never supplies a value, and approving the
request only acknowledges it for a person to set. A decided change is final
(`409 CONFLICT`). The MCP adapter has no tool for it: its tool list is held to a small token
budget, which the existing eleven already fill. An agent that can call the REST
API proposes directly; a person lists, approves, and rejects with
`magentos environments changes|approve|reject`.

### The parcel and sealed delivery

A runner reads everything its task receives in **one** call,
`GET /v1/tasks/{id}/parcel?lease_epoch=N&recipient=<hex>` (ADR 0018): the
environment and its variables, the secrets, and the approved skills, as typed
parts. Each part says whether the task **needs** it, how it may be **cached**
(`never` for secrets), and whether it **arrived** (`ok`, `disabled` when the
deployment has no vault, or `failed` with a reason). A runner stops when a
needed part failed and only warns about the others. The older
`/environment`, `/secrets`, and `/skills` routes remain for older runners.

`recipient` is a public key (64 hexadecimal characters) the runner makes in
memory for one attempt. With it the secrets arrive **sealed** (ADR 0019): the
server makes a one-use X25519 key, derives a symmetric key from the shared
secret and both public keys, and seals the list with the same authenticated
envelope as everything else, bound to the task and the lease. The private key
never leaves the runner, so an agent token used from another machine receives
values it cannot open, and an access log or proxy never sees one. Without
`recipient` the values travel as TLS carries them.

#### Trusted hosts

An environment's `require_trusted_host` (on by default) sends its secrets only
to a runner whose host an operator trusts. `magentos run` makes an Ed25519
identity key once, keeps it in its state directory (readable by its owner
only), and registers the public half with the host. The **first key a host
registers is kept**; a later registration with another key is refused, so a
stolen agent token cannot swap in its own. After comparing the key the server
shows (`magentos runner-hosts get`) with the machine's, an operator runs:

```bash
magentos runner-hosts trust --host-id <host-id>            # --revoke to stop
```

For each attempt the runner signs the key it asks the server to seal to, for
that task and lease. The server reads the vault and seals only when the
signature is a trusted host's; otherwise the secrets part comes back
`withheld` with a reason, and the runner stops, because secrets are a part the
task needs. A token used from a machine that is not an enrolled, trusted host
therefore receives no secret. Base-layer secrets, which belong to no
environment, do not ask for this.

If a machine loses its key file, the server refuses the new key for that host
(it keeps the first), and the old host stays trusted for a key nobody holds.
Delete both `host-id` and `host-key` in the runner's state directory
(`~/.local/state/magentos/runner`): the next run registers a new host, which an
operator trusts afresh, and the old one can be left to age out.

#### A delivered value never reaches the repository

Before it pushes, the runner looks at what the change adds, the lines the
commits introduce and their messages, for the value of any secret the task was
given (and the agent's own token). If one is there it **pushes nothing** and
releases the task, naming the secrets and never their values, so a harness that
copies a credential into a file or a commit message cannot publish it. Lines a
commit removes or leaves alone do not count, so a value already in the
repository does not block a task. Values shorter than four characters are not
looked for, as in the redaction of output.

Still to come: the encrypted cache and sealing values at rest through OpenBao
Transit.

### Sync with GitHub

A **sync link** mirrors one environment of a scope, or its base layer, with a
repository of a connected platform, or one of that repository's environments.
Every link has **one source** (ADR 0017): on a `push` Magentos is the source
and the platform is changed; on a `pull` the platform is and Magentos is
changed. Never both on one link, so nothing loops and nothing is merged over
values nobody can see. GitHub is the first platform.

```bash
magentos sync create --project <project-id> --environment staging \
  --connection-id <connection-id> --repository acme/app \
  --remote-environment staging --direction push
magentos sync plan   --project <project-id> --link-id <link-id>   # changes nothing
magentos sync run    --project <project-id> --link-id <link-id>
magentos sync list   --project <project-id>
magentos sync delete --project <project-id> --link-id <link-id>   # the platform keeps its values
```

The routes are `/v1/{scope}/{id}/sync-links` (`GET`, `POST`) and
`…/sync-links/{link_id}` (`DELETE`), `…/plan` and `…/run` (`POST`), guarded by
`io.magentos.environment.manage`. The connection must be one the scope may use:
a project or repository, what its project can; an organization or user, only
its own. The platform's token never leaves the API.

What a run does:

- **Variables** are compared by name and value: a push creates or updates them
  on the platform, a pull creates or updates them in Magentos.
- **Secrets** are never disclosed by a platform, so a push **writes every one**
  it holds (each sealed to the key GitHub publishes for the target, in
  libsodium's anonymous-box format, so the value never travels in the clear),
  and a pull only **names** the secrets the platform holds that Magentos does
  not, for a person to set. A pull never deletes a secret.
- Nothing is deleted from the destination unless the link has `prune`, which is
  off by default.
- A run goes on past a step the platform refuses and lists each failure, and the
  link records how the last run ended.

## Names and values

A name is an environment variable name, `^[A-Z_][A-Z0-9_]{0,127}$`. Names
that would change how the runner's processes run are refused: `PATH`, `HOME`,
`SHELL`, `USER`, `PWD`, `TMPDIR`, and anything starting with `MAGENTOS_`,
`LD_`, `DYLD_`, or `GIT_`. A value is non-empty UTF-8 of at most 64 KiB with
no NUL byte.

## Exposure

| Exposure | Checks get it | Harness (the model) gets it |
| --- | --- | --- |
| `checks` (default) | yes | no |
| `harness` | yes | yes |

`checks` is hygiene, not a boundary. The checks run code the model wrote, so a
model that wants a `checks` secret can write a test that prints or sends it.
Give runners **test-grade credentials only**: a throwaway database, sandbox
keys with low limits. Never put a production credential in a scoped secret.

The runner keeps the values in memory and never writes them to the run
directory. It redacts every value of four characters or more from each
process's output, line by line, before the output reaches `harness.log`,
`checks.log`, a quoted failure, or the prompt of a fix round: it shows
`[secret NAME]` instead. Each line of a multi-line value, such as a PEM key, is
matched on its own. Redaction catches a value printed as is, not one that was
encoded or split.

The same redaction applies to the output the runner sends to Magentos so
people can watch the attempt (see [RUNNER.md](RUNNER.md#watching-attempts)).

## Using them

Only administrators manage secrets (`io.magentos.secret.manage` in
`GET /v1/me`). The value is read from a file or standard input, never from the
command line, where shell history and process listings would keep it:

```bash
printf '%s' 'postgres://test:test@db:5432/test' \
  | magentos secrets set TEST_DATABASE_URL --project <project-id>
magentos secrets set SANDBOX_KEY --organization <org-id> --exposure harness \
  --value-file ./sandbox-key.txt
magentos secrets set DATABASE_URL --repository <repository-id> --environment test \
  --value-file ./test-db-url.txt
magentos secrets list --project <project-id>
magentos secrets delete TEST_DATABASE_URL --project <project-id>
```

`magentos run` fetches a task's secrets after it prepares the worktree, with
the lease it holds (`io.magentos.task.secrets` in `GET /v1/me`). A secret
replaces a variable of the same name from `.magentos.toml` or the harness
profile, and the session warns, naming the variable. If the API has no secret
store, the session goes on with none; any other failure releases the task.

The MCP adapter has no tool for secrets: a model never asks for them.

## Deleting

Deleting a secret deletes every version of its value in the vault, then its
record. A secret on an organisation, user, or project blocks deleting it
unless the delete is forced; a forced delete purges the values from the vault
first. A runner that already fetched a value keeps it until its task ends.

## Configuration

The API turns secrets on when `MAGENTOS_SECRETS_BACKEND` is set. Unset, the
secret routes answer `404 SECRETS_DISABLED` and `GET /v1/me` lists neither
capability.

| Variable | Purpose |
| --- | --- |
| `MAGENTOS_SECRETS_BACKEND` | `openbao`, or unset to turn secrets off |
| `MAGENTOS_OPENBAO_URL` | OpenBao's URL, such as `http://openbao:8200` |
| `MAGENTOS_OPENBAO_MOUNT` | The KV version 2 mount (default `magentos`) |
| `MAGENTOS_OPENBAO_NAMESPACE` | A namespace, sent as `X-Vault-Namespace` |
| `MAGENTOS_OPENBAO_ROLE_ID`, `MAGENTOS_OPENBAO_SECRET_ID` | AppRole login |
| `MAGENTOS_OPENBAO_TOKEN` | A fixed token, for local development only |

Each of the last four also reads from a file named by the same variable with
`_FILE` appended. The API logs in by AppRole and logs in again when the vault
refuses its token. When the vault cannot be reached, calls answer
`503 SECRET_STORE_UNAVAILABLE`, which is retryable; other vault failures
answer `502 SECRET_STORE_ERROR`. HashiCorp Vault speaks the same API.

The API's policy needs no more than this mount:

```hcl
path "magentos/data/*"     { capabilities = ["create", "read", "update", "delete"] }
path "magentos/metadata/*" { capabilities = ["read", "list", "delete"] }
```

### Local stack

```bash
echo "MAGENTOS_OPENBAO_SEAL_KEY=$(openssl rand -hex 32)" >> .env
echo "MAGENTOS_SECRETS_BACKEND=openbao" >> .env
docker compose --profile secrets up -d
```

`openbao` runs one node with Raft storage on the `openbao-data` volume,
unsealed at start by the static key. Keep that key: without it the vault
cannot be opened. `openbao-init` runs `docker/openbao/bootstrap.sh` on each
`up`. The first time, it initialises the vault and keeps the root token in the
`openbao-state` volume. Each time, it makes sure the `magentos/` mount, the
`magentos-api` policy, and its AppRole exist, and it leaves the AppRole's ids
in `openbao-approle`, which the API mounts read-only. To start over, remove
the three `openbao-*` volumes.

### Production

The local stack is for development. In production:

- Run OpenBao with TLS, highly available (Raft with three or five nodes, or
  PostgreSQL storage), and seal it with a cloud KMS or an HSM rather than a
  static key.
- Hand the API its AppRole secret id by file, from your platform's secret
  mechanism, with a TTL, and rotate it.
- Keep the root token out of every running system; revoke it once set up.
- Audit with OpenBao's own audit devices besides `secret_reads`.

## Not yet

- Console screens for secrets on organisation, user, and project pages.
- Lease-scoped dynamic credentials: a database role whose credentials live as
  long as the task's lease and are revoked on release.
- An OpenBao namespace per organisation.
- Kubernetes login for the API.
- Users managing their own user-scoped secrets.
