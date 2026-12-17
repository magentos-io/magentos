# On-premises (one machine)

The repository's development stack on a machine of your own network, with HTTPS
on a LAN host name. It builds from source (`docker compose up --build`), so it
needs a checkout; it is meant for a team trying Magentos or a homelab, not for
production (see `deploy/docker` for that).

It `include`s the root `compose.yaml`, so every service, profile, and variable
documented in docs/LOCAL_DEVELOPMENT.md works here, and adds Caddy on ports 80
and 443.

## Start

```bash
cd deploy/dev
cp .env.example .env     # fill in the three keys
docker compose up -d --build
```

Give the machine a name on your network (a DNS record, or a hosts-file line on
each client) and open `https://<MAGENTOS_LAN_HOST>`. Sign in with
`MAGENTOS_OPERATOR_TOKEN`.

## Trust the certificate

Caddy issues the certificate from its own authority. Export its root once and
trust it on each device:

```bash
docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt ./magentos-root.crt
```

Add `magentos-root.crt` to the device's trusted roots (macOS Keychain, Windows
"Trusted Root Certification Authorities", or `update-ca-certificates` on Linux).
Without it browsers warn; the API and CLI work with `--insecure` or the
certificate configured.

## Back up and restore

PostgreSQL holds three databases (`magentos`, `magentos_identity`,
`magentos_analytics`). The root stack's credentials are `magentos`/`magentos`:
change them in a stack that leaves your machine.

```bash
for db in magentos magentos_identity magentos_analytics; do
  docker compose exec -T postgres pg_dump -U magentos -Fc "$db" > "$db.dump"
done
# restore into a fresh stack
docker compose exec -T postgres pg_restore -U magentos --clean --if-exists -d magentos < magentos.dump
```

Keep `MAGENTOS_SECRET_KEY` and `MAGENTOS_IDENTITY_SECRET_KEY` with the dumps:
without them the stored credentials cannot be decrypted.

## Limits

- The root stack publishes its service ports (8080, 8085, 5432, 4222, and more)
  on the host for development. Firewall them from the network, or use
  `deploy/docker`, which publishes only the proxy.
- The default database password is the development one.
