# Identity service

`magentos-identity` decides who may act in Magentos. It is a service of its
own, with its own database, and the only one that holds credentials: every
other service trusts a caller by verifying a short-lived **access token** the
identity service signed.

## Status

The service owns its database, signs with rotating Ed25519 keys that it
publishes as a JWKS, holds agent keys, and exchanges agent keys and the
operator token for access tokens. The API holds no credential any more: it
accepts only access tokens, and exchanges here the credentials clients still
send. People are [accounts](#accounts) here, invited by email, and the control
plane's users follow them by events. They [sign in](#signing-in) through the
deployment's OIDC providers, at the service's routes; the CLI and console
flows that use them come next (see [Roadmap](#roadmap)). What a person may do
is decided by the control plane, from the roles they hold there (see
[Authorization](AUTHORIZATION.md)).

## How services trust it

```text
caller ── credential ──▶ magentos-identity ── access token (JWT, EdDSA, 5 min) ──▶ caller
caller ── Bearer <access token> ──▶ api / shell / mcp
                                     └─ verifies it locally against the cached JWKS
caller ── Bearer <credential> ──▶ api ── exchange (cached until shortly before exp) ──▶ magentos-identity
```

The last line keeps existing clients working: a CLI, MCP adapter, or runner
that sends `MAGENTOS_TOKEN=mag_…` or the operator token reaches the API as
before, and the API exchanges the credential itself, once per token lifetime.
It keeps the access token in memory under the credential's SHA-256, never the
credential. When the identity service cannot be reached for a credential it
has no token for, the API answers `503 IDENTITY_UNAVAILABLE`; requests with a
cached or presented access token keep working.

The API also forwards `/identity/*` unchanged to the service
(`MAGENTOS_IDENTITY_URL`), so clients and the browser console reach it through
the API's origin. Set `MAGENTOS_IDENTITY_PUBLIC_URL` to that origin, so the
tokens' issuer is the URL clients see.

- An access token is a JWT signed with Ed25519 (`alg: EdDSA`) whose `kid`
  names the signing key. Its claims are `iss` (the service's public URL),
  `aud` (`io.magentos`), `sub` (the holder's resource name, such as
  `mrn:io.magentos:agent:<uuid>`), `iat`, `exp`, `jti`, and `kind` (`user`,
  `agent`, `operator`, or `service`), with `project` for agents, `scopes` for
  services, and for users `idp`,
  the identity provider they signed in through, and `instance_role`
  (`admin` or `member`, absent meaning member).
- Services verify tokens with the `magentos-auth-token` crate. It fetches the
  keys from `<issuer>/.well-known/jwks.json`, `/identity/.well-known/jwks.json`
  on the service, and caches them: an unknown
  `kid` triggers a refetch at most every 10 seconds, the cache is refreshed
  every 5 minutes, and a failed refresh keeps the cached keys. No request
  waits on the identity service.
- Because tokens are short-lived, revoking a credential takes effect within
  one token lifetime, without a deny list.

## Signing keys

One key signs at a time. A new key is created and published 10 minutes
before it starts signing, longer than any verifier keeps its cache, so no
verifier meets a token from a key it has not fetched. A replaced key stays
published until the last token it signed has expired (the token lifetime plus
90 seconds), then it is deleted. Every replica checks once a minute; a
PostgreSQL advisory lock makes them take turns, so a rotation creates one key
however many replicas run.

Private keys are stored only sealed: each with its own AES-256-GCM data key,
wrapped by `MAGENTOS_IDENTITY_SECRET_KEY`. That root key is the identity
service's own; never reuse the control plane's `MAGENTOS_SECRET_KEY`, so a
leak of one exposes nothing of the other. Like that key, it must never change
while sealed keys exist.

## Exchanging a credential

A client exchanges its credential at `POST /identity/v1/token` (RFC 8693,
form-encoded), then sends the access token as `Authorization: Bearer`:

```bash
curl -s http://127.0.0.1:8085/identity/v1/token \
  -d grant_type=urn:ietf:params:oauth:grant-type:token-exchange \
  -d subject_token_type=urn:ietf:params:oauth:token-type:access_token \
  --data-urlencode "subject_token=$MAGENTOS_TOKEN"
# {"access_token":"eyJ…","issued_token_type":"urn:ietf:params:oauth:token-type:access_token","token_type":"Bearer","expires_in":300}
```

- An **agent key** (`mag_…`) gives an agent token whose `sub` is the agent
  and `project` its project, while the key is neither revoked nor expired and
  its agent is neither disabled nor deleted.
- The **operator token** (`MAGENTOS_OPERATOR_TOKEN`) gives an operator token,
  logged as a warning each time. It is a bootstrap credential: once an
  [identity provider](#signing-in) is configured it is refused, with
  `the operator token is disabled once sign-in is configured`, and
  administrators who signed in take its place. To recover access when
  sign-in is broken, set `MAGENTOS_OPERATOR_TOKEN_RECOVERY=true` and restart:
  the token works again, each use is logged as an error, and its access
  tokens carry `"recovery": true`. Turn it off once access is back.
- Anything else is refused with `400 {"error": "invalid_request"}`, as OAuth
  clients expect. `magentos-client` exchanges and refreshes for you.

## Agent keys

The operator issues, lists, and revokes an agent's keys, with an operator
access token or the operator token itself, and an `Idempotency-Key` on each
change. An agent the service has not heard of yet, because its creation event
has not arrived, is `404 AGENT_UNKNOWN`: retry under the same key.

| Route | Does |
|---|---|
| `POST /identity/v1/agents/{agent_id}/tokens` | Issues a key, `{"expires_in_seconds"?}`; the key is in this response only |
| `GET /identity/v1/agents/{agent_id}/tokens` | Lists the agent's keys, without secrets |
| `DELETE /identity/v1/agent-tokens/{token_id}` | Revokes a key; tokens already exchanged from it last until they expire |

Only the prefix and a SHA-256 of a key are stored, and the change log never
records the hash.

The control plane still owns agents. The identity service follows them from
its events on NATS (`io.magentos.agent.>` and `io.magentos.resource.deleted.v1`)
with the durable JetStream consumer `magentos-identity`, applying each event
once. Disabling or deleting an agent, or deleting its project, stops its keys
from exchanging.

### Moving existing keys

Keys the control plane issued before keep working once copied:

```bash
magentos-identity import --from "postgres://…/magentos"
# docker compose run --rm identity import --from postgres://magentos:magentos@postgres:5432/magentos
```

The import copies agents and each key's id, prefix, and hash; running it
again changes nothing already copied. It is the only time the identity
service reads the control plane's database.

## Service keys

Background services that read another service, such as the worker's
[placement planner](PLACEMENT.md#the-planner) reading analytics' estimates,
hold a service key (`mags_…`). It exchanges, like an agent key, for an access
token of `kind` `service`, whose `sub` is `mrn:io.magentos:service:<key id>`
and whose `scopes` claim lists what it may do. The only scope is
`io.magentos.analytics.read`: analytics lets such a token read every project
and write nothing, and the control plane refuses service tokens on every
route.

```bash
magentos service-keys issue --name placement-planner --scope analytics-read
magentos service-keys list
magentos service-keys revoke --key-id <id>
```

| Route | Does |
|---|---|
| `POST /identity/v1/service-keys` | Issues a key, `{"name", "scopes", "expires_in_seconds"?}`; the key is in this response only |
| `GET /identity/v1/service-keys` | Lists every key, without secrets |
| `DELETE /identity/v1/service-keys/{key_id}` | Revokes a key; tokens already exchanged from it last until they expire |

The operator and administrators manage them, with an `Idempotency-Key` on
each change. Only the prefix and a SHA-256 of a key are stored, and the change
log never records the hash. Give the key to the worker as
`MAGENTOS_WORKER_ANALYTICS_TOKEN`: analytics exchanges it itself, so the
worker never refreshes a token.

## Accounts

A person is an **account** here, and a **user** in the control plane, with the
same id. The operator invites one by email; the account is `invited` until its
first sign-in makes it `active`, and `disabled` once it may no longer sign in.
Emails are stored lower-case and belong to one account.

| Route | Does |
|---|---|
| `POST /identity/v1/users` | Invite: `{"email": "alice@example.com", "display_name": "Alice"}` |
| `GET /identity/v1/users`, `GET /identity/v1/users/{id}` | Read accounts |
| `PATCH /identity/v1/users/{id}` | Change `email` or `display_name` |
| `POST /identity/v1/users/{id}/disable` | Disable; disabling twice keeps the first time |

Each change takes an `Idempotency-Key` and queues an event in the service's
own outbox, in the same transaction: `io.magentos.account.provisioned.v1`,
`.updated.v1`, or `.disabled.v1`, whose data is the account. A publisher sends
the outbox to the control plane's JetStream stream, with the source
`/io.magentos/identity` and the message id `identity-<position>`; the
control plane's workers apply each event once to their `users` table. Users
the control plane deletes are marked deleted here and leave every answer.

```bash
magentos users create --email alice@example.com --name Alice
magentos users disable --user-id "$user_id"
```

`magentos-identity import` also adopts the users the control plane created
before accounts moved here, as invited accounts without an email: give each
one with `PATCH /identity/v1/users/{id}` before its holder signs in.

## Signing in

People sign in through the deployment's **identity providers**, OIDC for now.
They are listed in a TOML file named by `MAGENTOS_IDENTITY_PROVIDERS_FILE`,
read at startup and recorded by slug, so a provider keeps its id (the `idp`
of its users' tokens) across restarts. A provider removed from the file is
disabled. Client secrets never go in the file: it names the variable or the
file that holds each one.

```toml
[[providers]]
slug = "dex"                       # in URLs: /identity/v1/login/dex
name = "Dex"                       # shown on sign-in pages
issuer = "http://127.0.0.1:5556/dex"
client_id = "magentos"
client_secret_env = "MAGENTOS_DEX_CLIENT_SECRET"  # or client_secret_file; neither for a public client
scopes = ["email", "profile"]      # besides openid; this is the default
provisioning = "invite_only"       # or "jit": a first sign-in creates the account
trust_email = false                # count emails as verified even when the provider does not say so
```

Register `<public URL>/identity/v1/oidc/callback` as the redirect URI at each
provider.

A client signs a person in with the authorization code flow and PKCE:

1. It sends the browser to `GET /identity/v1/login/{slug}` with its
   `redirect_uri`, a `code_challenge` (S256), and an optional `state`. Codes
   go only to loopback addresses (`127.0.0.1`, `localhost`, `[::1]`, any
   port), to the public URL's origin, and to the origins of
   `MAGENTOS_CONSOLE_URL`.
2. The service sends the browser to the provider with a state, nonce, and
   PKCE challenge of its own. The provider sends it back to
   `/identity/v1/oidc/callback`, which redeems the provider's code and
   verifies the ID token: issuer, audience, expiry, signature, and nonce. A
   state answers one callback.
3. The service sends the browser to the client's `redirect_uri` with a
   one-time `code` (`mic_…`, valid for a minute) and the client's `state`, or
   with `error=access_denied` and an `error_description`.
4. The client posts `grant_type=authorization_code`, `code`, `code_verifier`,
   and `redirect_uri` to `POST /identity/v1/token`. A wrong verifier spends
   the code.

The answer carries an access token and a **session token**
(`refresh_token`, `mis_…`). `grant_type=refresh_token` spends it for a new
access token and the next session token. Presenting a session token that was
already replaced means it was copied: the session ends, unless the
replacement was less than 10 seconds ago (two tabs refreshing together, or a
lost answer retried): that answer carries an access token and no new session
token, so the cookie stays the one the first answer set. The console's tabs
also take turns refreshing with the Web Locks API. A session also ends
after `MAGENTOS_SESSION_IDLE_TIMEOUT_SECONDS` unused, at
`MAGENTOS_SESSION_MAX_LIFETIME_SECONDS`, on `POST /identity/v1/logout` (form
field `refresh_token`), or when its account is disabled. Only a hash of each
session token is stored, and the change log keeps none.

A browser asks for **cookie mode** with the header `X-Magentos-Session:
cookie` on the token and logout requests: the session token is then set as
the `HttpOnly; SameSite=Strict` cookie `magentos_session`, scoped to
`/identity/v1` (and `Secure` when the public URL is https), and left out of
the body; refreshes and logouts read it from there, and a session that ends
clears it. A page on another origin can neither send that header, since the
service answers no CORS request, nor the cookie.

### Devices without a browser

A device that cannot open a browser, such as a terminal over SSH, signs in
with the device flow (RFC 8628):

1. It posts to `POST /identity/v1/device/authorize` and shows the
   `user_code` (such as `BDFH-JKLM`) and the `verification_uri`
   (`<public URL>/identity/v1/device`), valid for ten minutes.
2. On any browser, the person opens that page, enters the code, checks it
   matches, and continues with a provider. They sign in there as above.
3. The device polls `POST /identity/v1/token` with
   `grant_type=urn:ietf:params:oauth:grant-type:device_code` and its
   `device_code` every `interval` seconds. It hears `authorization_pending`
   until the person signed in, `slow_down` when it polls too often (each adds
   5 seconds), `access_denied` with the reason when the sign-in was refused,
   `expired_token` after ten minutes, and otherwise gets an access token and
   a session token, once.

Whoever holds a device the person approves acts as them, so the page tells
them to continue only for a sign-in they started. It cannot be framed, and
only a form posted from the page itself approves a device.

### Which account a sign-in reaches


1. The identity linked before, by the provider's stable subject. The email is
   never used again to find the account.
2. Otherwise, the **invited** account whose email the provider verified (or
   any email, with `trust_email`). The sign-in links the identity and
   activates the account.
3. An account that is already active refuses a new identity with its email:
   one provider cannot take over an account another one signs in to.
4. With `provisioning = "jit"`, or for a bootstrap admin, an account is created, active.
5. Otherwise the sign-in is refused.

People whose email is in `MAGENTOS_BOOTSTRAP_ADMIN_EMAILS` become
administrators (`instance_role` `admin`) when they sign in; everyone else is a
`member`. They need no invitation, only an email the provider verified: their
first sign-in creates their account, so a deployment that has just turned
sign-in on, and refuses the operator token, has someone to invite the rest. Administrators may do what the operator token did, including
inviting people and managing agent keys. Each change to an account is sent to the control plane as an event.

## Connected clients

A program such as an MCP client signs a person in through the browser and
then acts as **one of their agents**. It follows OAuth 2.1 for public clients
(PKCE with S256 only, no secret), so clients that implement the MCP
authorization specification need no configuration beyond the server's URL.
The design is in [ADR 0024](adr/0024-mcp-sign-in-through-the-browser.md) and
[docs/design/mcp-oauth.md](design/mcp-oauth.md).

```text
client ── POST /v1/oauth/register ─────────────▶ client_id (mcl_…)
client ── browser: GET /v1/oauth/authorize ────▶ provider sign-in (the usual flow)
                                                  account found, invited, or created
                                                  onboarding: an agent of your own
                                                  consent: pick an agent, approve
client ◀─ redirect_uri?code=mic_…&state ──────── (valid one minute)
client ── POST /v1/token (code, verifier) ─────▶ the agent's access token + session token
```

- **Registration** (`POST /identity/v1/oauth/register`, RFC 7591) takes
  `client_name` and `redirect_uris`: `https` addresses, `http` on loopback
  with any port, or the private scheme of an application; never a fragment.
  It is open to anyone, so it is bounded: at most 120 registrations an hour and
  5,000 live clients (`429` beyond), and a client unused for 30 days is
  forgotten. Only `token_endpoint_auth_method: none` is accepted.
- **Authorization** (`GET /identity/v1/oauth/authorize`) needs an exact
  `redirect_uri` the client registered, `response_type=code`, and a
  `code_challenge` with `code_challenge_method=S256`. `resource` is recorded
  but does not restrict the token. With one provider, the browser goes
  straight to it; with several, a page lists them. An unknown client or a
  redirect it did not register shows an error page and redirects nowhere.
- **The same sign-in.** The provider callback resolves the account by the
  rules of [Which account a sign-in reaches](#which-account-a-sign-in-reaches):
  an invitation, `provisioning = "jit"`, a bootstrap admin, or a refusal. A
  refusal ends the request with `error=access_denied`; no code exists.
- **Onboarding.** A person who owns no agent is told to register one in the
  console and come back; the request stays open for 30 minutes. The identity
  service only knows the agents it learned from events (`known_agents`,
  with their owner and name), so it never creates one. Agents recorded
  before the owner was kept have none until their next event or another
  `magentos-identity import`.
- **Consent.** The callback puts a secret in the person's browser (the
  `magentos_oauth` cookie, `HttpOnly`, `SameSite=Lax`, scoped to
  `/identity/v1/oauth`), and only that browser may decide. The page names the
  client and where it sends the person back, lists the agents they own, and
  approves with a form posted from the page itself. Denying redirects with
  `error=access_denied`.
- **Tokens.** Redeeming the code (`grant_type=authorization_code`, with
  `client_id`, `code_verifier`, and `redirect_uri`) gives an access token
  *of the agent*: `kind` is `agent`, `sub` the agent, `project` its project,
  and `act.sub` the person who delegated it. The API and the MCP server see
  an ordinary agent; audit reads "agent X, delegated by person Y". The
  session token rotates like any other.
- **Scope.** The agent's tokens a client gets carry the scope
  `io.magentos.mcp`. The MCP server takes only tokens with it, so an agent's own
  token is not a connected client's. The API narrows such a token to the routes
  the MCP tools call (`task_list`, `task_get`, `task_next`, `task_claim`,
  `task_renew`, `task_release`, `change_propose`, `verification_submit`,
  `capability_request`, `change_get`, `change_list`; see [MCP.md](MCP.md#tools)):
  everything else an agent's key reaches, such as secrets, environments,
  parcels, runner hosts, and `GET /v1/me`, answers `403`. The Git proxy still
  takes it, as the task's branch is pushed with the token the MCP server
  uses. `resource` names the MCP endpoint the client asks for; with
  `MAGENTOS_OAUTH_RESOURCES` set, any other is refused with `invalid_target`.
- **Listing and ending.** A signed-in person lists the sessions of the
  clients they approved (`GET /identity/v1/oauth/sessions`: client name, agent,
  last use, end) and ends one (`DELETE /identity/v1/oauth/sessions/{id}`, with an
  `Idempotency-Key`; ending it twice changes nothing, and another person's is
  `404`). The console offers both on the account page. The client's access token
  lasts until it expires (`MAGENTOS_ACCESS_TOKEN_TTL_SECONDS`); its next refresh
  fails. The operator and agents have no such sessions: `403`. A client whose
  session is in use is not forgotten as unused.
- **Ending.** The session ends when the agent is disabled, deleted, or no
  longer the person's, when the person is disabled, at logout, idle, or at its
  maximum lifetime. A code that comes back after it was spent ends the
  sessions it opened. Access tokens last `MAGENTOS_ACCESS_TOKEN_TTL_SECONDS`.
- **Discovery.** `GET /identity/.well-known/oauth-authorization-server`
  (RFC 8414) lists the endpoints. Clients that look under an issuer with a
  path ask for `/.well-known/oauth-authorization-server/identity`, which the
  API forwards, and for `/identity/.well-known/openid-configuration`, which
  serves the same document.

## Signing in from the CLI

```bash
magentos login                    # in the browser; --provider <slug> when there are several
magentos login --device           # with a code entered on any other device, such as over SSH
magentos login --with-token < t   # keep an agent token, or the operator token before sign-in
magentos auth status              # which credential is in use, and whom it signs in
magentos logout                   # end the session and forget the credential
```

The browser sign-in listens on a free loopback port for the redirect and
proves it started the sign-in with PKCE. The CLI keeps the session token, and
trades it for access tokens as they expire; each trade replaces the session
token, which the CLI saves at once.

`--store` picks where the credential is kept:

| Store | Where | Default |
|---|---|---|
| `keychain` | macOS Keychain, Windows Credential Manager, or the Linux kernel keyring (forgotten on reboot), service `io.magentos` | macOS, Windows |
| `home` | `~/.magentos/credentials.toml` | elsewhere |
| `project` | `.magentos/credentials.toml` of the working copy, listed in `.git/info/exclude` | |

The files keep one credential per API URL, with mode 0600 in a 0700
directory; one that other users may read is refused. Each command uses, in
order: `--token` or `MAGENTOS_TOKEN`, the nearest project file, the home
file, then the keychain. `magentos health` and `magentos git-credential` use
only `--token` or `MAGENTOS_TOKEN`.

`magentos-client` does the same for any front end: give a
`session::Session` to `ClientBuilder::session`, with a `SessionStore` that
keeps each new session token.

## Database

The service owns the PostgreSQL database `magentos_identity`. No other service
connects to it: they verify its tokens with the published keys and learn
about its changes from events. On startup the service creates the database if
it is missing and the role may create one, then applies the migrations in
`migrations/identity/`.

In production, give it a role of its own that has no access to the control
plane's database, and the reverse. Point `DATABASE_URL` at a separate
PostgreSQL instance when identity data needs its own backups, availability, or
compliance scope; nothing else changes.

## Configuration

Everything is read from the environment at startup.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | The identity database, such as `postgres://…/magentos_identity` |
| `MAGENTOS_IDENTITY_SECRET_KEY` | required | Base64-encoded 32-byte root key that seals private keys: `openssl rand -base64 32` |
| `MAGENTOS_IDENTITY_SECRET_KEY_VERSION` | `v1` | Version recorded with what that key sealed |
| `MAGENTOS_IDENTITY_PUBLIC_URL` | required | The base URL clients reach `/identity` at; the tokens' `iss` is `<this>/identity` |
| `MAGENTOS_OPERATOR_TOKEN` | unset | Bootstrap credential of at least 32 characters, exchanged for operator tokens until an identity provider is configured |
| `MAGENTOS_OPERATOR_TOKEN_RECOVERY` | `false` | `true` keeps the operator token working despite sign-in, to recover access |
| `MAGENTOS_NATS_URL` | unset | NATS server of the control plane's events; unset, new agents get no key |
| `MAGENTOS_EVENT_STREAM` | `MAGENTOS_EVENTS` | JetStream stream of those events |
| `MAGENTOS_EVENT_CONSUMER` | `magentos-identity` | Durable consumer name, shared by the replicas of one deployment |
| `MAGENTOS_IDENTITY_BIND_ADDRESS` | `0.0.0.0:8085` | Where the HTTP server listens |
| `MAGENTOS_ACCESS_TOKEN_TTL_SECONDS` | `300` | Lifetime of an access token, from 60 to 3600 |
| `MAGENTOS_SIGNING_KEY_ROTATION_DAYS` | `30` | How long one key signs before the next takes over |
| `MAGENTOS_IDENTITY_PROVIDERS_FILE` | unset | TOML file of the [identity providers](#signing-in); unset, nobody signs in |
| `MAGENTOS_BOOTSTRAP_ADMIN_EMAILS` | unset | Comma-separated emails of those who administer the deployment once signed in |
| `MAGENTOS_CONSOLE_URL` | unset | Comma-separated URLs of consoles on another origin, which may receive sign-in codes |
| `MAGENTOS_OAUTH_RESOURCES` | unset | Comma-separated URLs of the MCP endpoints connected clients may ask tokens for, such as `https://mcp.example.com/mcp`; unset accepts any URL |
| `MAGENTOS_SESSION_IDLE_TIMEOUT_SECONDS` | `1209600` (14 days) | A session unused this long ends |
| `MAGENTOS_SESSION_MAX_LIFETIME_SECONDS` | `7776000` (90 days) | A session ends this long after sign-in |

## Endpoints

Every route but `/healthz` is under `/identity`, so a gateway forwards one
prefix unchanged.

| Route | Answer |
|---|---|
| `GET /identity/.well-known/jwks.json` | The published public keys, cacheable for 60 seconds |
| `POST /identity/v1/token` | An access token for a credential, a sign-in code, or a session token (see above) |
| `POST /identity/v1/logout` | Ends a session; always `204` |
| `GET /identity/v1/providers` | The providers people may sign in through; public |
| `GET /identity/v1/login/{slug}`, `GET /identity/v1/oidc/callback` | The [sign-in](#signing-in) flow |
| `POST /identity/v1/device/authorize`, `GET /identity/v1/device`, `POST /identity/v1/device/login/{slug}` | The [device flow](#devices-without-a-browser) |
| `GET /identity/v1/oauth/sessions`, `DELETE /identity/v1/oauth/sessions/{id}` | A person's [connected sessions](#connected-clients): list and end |
| `GET /identity/.well-known/oauth-authorization-server` (also `openid-configuration`) | The [connected clients](#connected-clients) metadata |
| `POST /identity/v1/oauth/register`, `GET /identity/v1/oauth/authorize`, `GET /identity/v1/oauth/login/{slug}`, `GET`/`POST /identity/v1/oauth/consent` | The [connected clients](#connected-clients) flow |
| `/identity/v1/agents/…`, `/identity/v1/agent-tokens/…` | Agent keys (see above) |
| `GET /healthz` | `ok` |

## Local development

Compose runs the service as `identity` on `http://127.0.0.1:8085`, and the
`api` service forwards `/identity` to it and checks every token against it.
Add its root key to `.env` first:

```bash
echo "MAGENTOS_IDENTITY_SECRET_KEY=$(openssl rand -base64 32)" >> .env
docker compose up -d
curl http://127.0.0.1:8080/identity/.well-known/jwks.json
```

`MAGENTOS_PUBLIC_URL` (default `http://127.0.0.1:8080`) sets both the
service's public URL and the issuer the API expects; change it when clients
reach the API at another address.

The consumer test runs against a real NATS only when asked:
`MAGENTOS_TEST_NATS_URL=nats://127.0.0.1:4222 cargo test -p magentos-identity`.

Or run it from source against the Compose PostgreSQL:

```bash
DATABASE_URL=postgres://magentos:magentos@127.0.0.1:5432/magentos_identity \
MAGENTOS_IDENTITY_SECRET_KEY="$(openssl rand -base64 32)" \
MAGENTOS_IDENTITY_PUBLIC_URL=http://127.0.0.1:8080 \
MAGENTOS_OPERATOR_TOKEN="$MAGENTOS_OPERATOR_TOKEN" \
MAGENTOS_NATS_URL=nats://127.0.0.1:4222 \
cargo run --package magentos-identity
```

Then start the API with `MAGENTOS_IDENTITY_URL=http://127.0.0.1:8085` (see
[Local development](LOCAL_DEVELOPMENT.md#run-without-docker-compose)).

## Roadmap

1. Sign-in from the CLI (`magentos login`: browser, device code, or token)
   and the web console, a local OIDC provider in Compose, and the operator
   token turning off once sign-in is configured.
2. Per-organization identity providers. (Roles are held in the control plane:
   see [Authorization](AUTHORIZATION.md).)
3. SAML.
