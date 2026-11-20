# Identity service

`magentos-identity` decides who may act in Magentos. It is a service of its
own, with its own database, and the only one that holds credentials: every
other service trusts a caller by verifying a short-lived **access token** the
identity service signed.

## Status

The service runs, owns its database, and signs with rotating Ed25519 keys
that it publishes as a JWKS. It does not issue tokens yet: exchanging the
operator token, agent keys, and SSO sign-ins for access tokens, real user
accounts, and organization roles come next (see
[Roadmap](#roadmap)). Until then the API still checks the operator token and
agent tokens itself.

## How services trust it

```text
caller ── credential ──▶ magentos-identity ── access token (JWT, EdDSA, 5 min) ──▶ caller
caller ── Bearer <access token> ──▶ api / shell / mcp
                                     └─ verifies it locally against the cached JWKS
```

- An access token is a JWT signed with Ed25519 (`alg: EdDSA`) whose `kid`
  names the signing key. Its claims are `iss` (the service's public URL),
  `aud` (`io.magentos`), `sub` (the holder's resource name, such as
  `mrn:io.magentos:agent:<uuid>`), `iat`, `exp`, `jti`, and `kind` (`user`,
  `agent`, or `operator`), with `project` for agents and `idp` for users
  signed in through an identity provider.
- Services verify tokens with the `magentos-auth-token` crate. It fetches the
  keys from `<issuer>/.well-known/jwks.json` and caches them: an unknown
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
| `MAGENTOS_IDENTITY_PUBLIC_URL` | required | The service's public URL, also the tokens' `iss` |
| `MAGENTOS_IDENTITY_BIND_ADDRESS` | `0.0.0.0:8085` | Where the HTTP server listens |
| `MAGENTOS_ACCESS_TOKEN_TTL_SECONDS` | `300` | Lifetime of an access token, from 60 to 3600 |
| `MAGENTOS_SIGNING_KEY_ROTATION_DAYS` | `30` | How long one key signs before the next takes over |

## Endpoints

| Route | Answer |
|---|---|
| `GET /.well-known/jwks.json` | The published public keys, cacheable for 60 seconds |
| `GET /healthz` | `ok` |

## Local development

Compose runs the service as `identity` on `http://127.0.0.1:8085`. Add its
root key to `.env` first:

```bash
echo "MAGENTOS_IDENTITY_SECRET_KEY=$(openssl rand -base64 32)" >> .env
docker compose up -d identity
curl http://127.0.0.1:8085/.well-known/jwks.json
```

Or run it from source against the Compose PostgreSQL:

```bash
DATABASE_URL=postgres://magentos:magentos@127.0.0.1:5432/magentos_identity \
MAGENTOS_IDENTITY_SECRET_KEY="$(openssl rand -base64 32)" \
MAGENTOS_IDENTITY_PUBLIC_URL=http://127.0.0.1:8085 \
cargo run --package magentos-identity
```

## Roadmap

1. Token exchange: the operator token (accepted only until SSO is enabled)
   and agent keys, which move here from the control plane, for access tokens;
   the API then verifies access tokens only.
2. Real users: accounts with an email, invited to one identity provider or
   provisioned on first sign-in, projected to the control plane by events.
3. Sign-in with OIDC, from the CLI (`magentos login`: browser, device code,
   or token) and the web console.
4. Organization roles and per-organization identity providers.
5. SAML.
