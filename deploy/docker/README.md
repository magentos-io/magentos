# Production Compose

Runs Magentos on one host you operate, from the images published to the
registry: no build, no source checkout. For a laptop use the repository's root
`compose.yaml` instead; for several hosts use `deploy/kubernetes` or
`deploy/aws`.

```
internet ──80/443──▶ Caddy (TLS) ──▶ api ──▶ identity, analytics
                          │            │
                          │            └──▶ PostgreSQL, NATS, worker
                          ├── /shell/ws ──▶ shell      (profile `shell`)
                          └── mcp.<host> ─▶ mcp        (profile `mcp`)
```

Only Caddy publishes ports. PostgreSQL and NATS are reachable from the other
services only. The shell sits on a network of its own with the api and Caddy.

## Start

1. Point a DNS record for `MAGENTOS_HOST` (and `mcp.<host>` if you use the MCP
   profile) at the host, and open ports 80 and 443.
2. `cp .env.example .env`, then fill in the passwords and keys it lists. Keep
   the root keys: **`MAGENTOS_SECRET_KEY` and `MAGENTOS_IDENTITY_SECRET_KEY`
   must never change** once data exists.
3. `docker compose up -d`. Add `--profile shell` or `--profile mcp` for those
   services (set `MAGENTOS_SHELL_ENABLED=true` for the shell).

Caddy obtains a Let's Encrypt certificate on first start. Sign in with
`MAGENTOS_OPERATOR_TOKEN` until you configure an identity provider
(docs/IDENTITY.md): put its `providers.toml` in `deploy/docker/identity/`.

## Operate

- **Upgrade:** set `MAGENTOS_VERSION` to the new release and run
  `docker compose pull && docker compose up -d`. Each service applies its own
  migrations at startup; concurrent runs are serialized.
- **Back up:** the `postgres-data` volume holds three databases (`magentos`,
  `magentos_identity`, `magentos_analytics`). Dump them with
  `docker compose exec postgres pg_dump -U magentos -Fc <database> > <database>.dump`.
  `nats-data` is JetStream's store, `git-mirrors` a cache that is rebuilt from
  the Git host.
- **Logs:** `docker compose logs -f api`.

## Limits

- One host, so no redundancy: a reboot or an image upgrade is a short outage.
- OpenBao (docs/SECRETS.md) is not part of this stack.
- Validate edits with `docker compose --env-file .env config --quiet`.
