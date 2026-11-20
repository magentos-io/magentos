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
plane's users follow them by events. Signing in with SSO, and organization
roles, come next (see [Roadmap](#roadmap)).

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
  `agent`, or `operator`), with `project` for agents, and for users `idp`,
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
  logged as a warning each time. It is a bootstrap credential: SSO replaces it.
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
| `MAGENTOS_OPERATOR_TOKEN` | unset | Bootstrap credential of at least 32 characters, exchanged for operator tokens |
| `MAGENTOS_NATS_URL` | unset | NATS server of the control plane's events; unset, new agents get no key |
| `MAGENTOS_EVENT_STREAM` | `MAGENTOS_EVENTS` | JetStream stream of those events |
| `MAGENTOS_EVENT_CONSUMER` | `magentos-identity` | Durable consumer name, shared by the replicas of one deployment |
| `MAGENTOS_IDENTITY_BIND_ADDRESS` | `0.0.0.0:8085` | Where the HTTP server listens |
| `MAGENTOS_ACCESS_TOKEN_TTL_SECONDS` | `300` | Lifetime of an access token, from 60 to 3600 |
| `MAGENTOS_SIGNING_KEY_ROTATION_DAYS` | `30` | How long one key signs before the next takes over |

## Endpoints

Every route but `/healthz` is under `/identity`, so a gateway forwards one
prefix unchanged.

| Route | Answer |
|---|---|
| `GET /identity/.well-known/jwks.json` | The published public keys, cacheable for 60 seconds |
| `POST /identity/v1/token` | An access token for a credential (see above) |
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

1. Sign-in with OIDC, from the CLI (`magentos login`: browser, device code,
   or token) and the web console.
2. Organization roles and per-organization identity providers.
3. SAML.
