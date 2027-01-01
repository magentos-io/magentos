# Deployment

Four ways to run Magentos beyond `docker compose up` on a laptop. They run the
same images and read the same environment variables; only the infrastructure
around them differs. Each has its own README under [`deploy/`](../deploy/README.md).

| Target | For | Edge | Database |
|---|---|---|---|
| [`deploy/dev`](../deploy/dev/README.md) | A team or homelab, one machine, built from source | Caddy with a local CA | the stack's PostgreSQL |
| [`deploy/docker`](../deploy/docker/README.md) | One host in production | Caddy with Let's Encrypt | the stack's PostgreSQL |
| [`deploy/kubernetes`](../deploy/kubernetes/README.md) | A cluster (Helm) | your Ingress | external, or bundled for demos |
| [`deploy/aws`](../deploy/aws/README.md) | AWS (Terraform) | ALB with ACM | RDS PostgreSQL |

## What every target provides

- **The services:** `api` (serves the console, forwards `/identity` and
  `/analytics`), `identity`, `analytics`, `worker`, and optionally `shell` and
  `mcp`. They are the `api`, `identity`, `analytics`, `worker`, `mcp`, and
  `shell` images the release publishes to `ghcr.io/magentos-io/magentos/<service>`,
  tagged with the release version. Pin a version; do not run `latest`.
- **PostgreSQL** with three databases, `magentos`, `magentos_identity`, and
  `magentos_analytics`. Identity and analytics create theirs on first start, so
  the role needs `CREATEDB`.
- **NATS with JetStream** on persistent storage.
- **One public origin.** The API serves the console and forwards the identity and
  analytics services under `/identity` and `/analytics`, so clients, tokens, and
  sign-in callbacks use a single host (`MAGENTOS_PUBLIC_URL`). The shell's
  WebSocket (`/shell/ws`) and the MCP server (`mcp.<host>`) are the only other
  routes. Browser sign-in for MCP clients also needs
  `/.well-known/oauth-authorization-server/identity` and
  `/.well-known/openid-configuration/identity` on the main host to reach the
  API, which forwards them: a proxy that routes only `/identity` and `/v1`
  must send these two paths too. `mcp.<host>` serves
  `/.well-known/oauth-protected-resource` itself.
- **Long-lived connections.** The change log and live attempts are
  server-sent events, and the shell is a WebSocket: every proxy in front must
  not buffer and must allow idle times of an hour or more.

## Secrets

Three values are generated once and never replaced:

- `MAGENTOS_SECRET_KEY`, the control plane's root key, which encrypts stored
  connection credentials (the worker needs the same);
- `MAGENTOS_IDENTITY_SECRET_KEY`, the identity service's own root key, which
  must differ;
- `MAGENTOS_OPERATOR_TOKEN`, the bootstrap credential, exchanged for operator
  tokens until an identity provider is configured ([Identity](IDENTITY.md)).

Losing or changing a root key makes the data it protected unreadable: back them
up with the database dumps.

## Migrations

Each service applies its own migrations at startup, and concurrent runs are
serialized, so rolling upgrades are safe. A separate pre-deployment job would
need a migrate-only command that the services do not have yet.

## Choosing

- Trying it on your own network: `deploy/dev`.
- One server and no cluster: `deploy/docker`.
- You already run Kubernetes: `deploy/kubernetes`.
- You want AWS to run it: `deploy/aws`; its README compares the `minimal`,
  `standard`, and `ha` profiles and what each costs to leave running.

How the decision for AWS was made is in
[ADR 0012](adr/0012-aws-runs-on-fargate-behind-an-alb.md).

## Not covered

OpenBao for scoped secrets ([Secrets](SECRETS.md)) is not part of any target
yet; the `downloader` and `cli` profiles of the root stack are development
conveniences; and none of the targets runs agents: runners are separate
processes that connect to the API ([Runner](RUNNER.md)).
