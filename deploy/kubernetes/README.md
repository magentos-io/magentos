# Kubernetes (Helm)

A Helm chart for the control plane: api, identity, analytics, worker, and the
optional shell and MCP server, behind one Ingress. PostgreSQL is external by
default; NATS is bundled by default.

```
Ingress ─ /shell/ws ─▶ shell        (shell.enabled)
        ─ mcp.<host> ─▶ mcp         (mcp.enabled)
        ─ everything else ─▶ api ──▶ identity, analytics   (it forwards /identity, /analytics)
                              worker ──▶ outbox ──▶ NATS (bundled StatefulSet, or nats.url)
                  PostgreSQL: postgres.host (external), or postgres.bundled for demos
```

## Install

1. Create the Secrets (the chart never invents the root keys when you manage
   them yourself; `examples/values-external.yaml` shows the commands):
   - `magentos-keys` with `secret-key`, `identity-secret-key`, `operator-token`;
   - `magentos-postgres` with `password`.
2. Point `postgres.host` at a PostgreSQL 15+ whose role may create databases
   (identity and analytics create `magentos_identity` and `magentos_analytics`).
3. `helm install magentos deploy/kubernetes/magentos -f my-values.yaml`.

For a quick look without an external database:

```bash
helm install magentos deploy/kubernetes/magentos \
  --set postgres.bundled.enabled=true \
  --set secrets.values.secretKey="$(openssl rand -base64 32)" \
  --set secrets.values.identitySecretKey="$(openssl rand -base64 32)" \
  --set secrets.values.operatorToken="$(openssl rand -hex 32)"
```

The bundled PostgreSQL is one pod with one volume and no backups. Keys set this
way live in the release's values and Helm's history: use `existingSecret` for
anything real. **The two root keys must never change** once data exists.

## What it sets up

- Every pod runs as uid 10001, non-root, with a read-only root filesystem
  (`/tmp` is an `emptyDir`), no capabilities, and the runtime's default seccomp
  profile. Nothing mounts a service account token.
- The Ingress raises the proxy timeouts and turns off buffering, for the
  server-sent events and the shell's WebSocket (the defaults suit ingress-nginx;
  change `ingress.annotations` for another controller).
- `podDisruptionBudget` for the api and identity once they run more than one
  replica; an optional `HorizontalPodAutoscaler` for the api; an optional
  `NetworkPolicy` (`networkPolicy.enabled`), which needs a CNI that enforces it.
- The Git proxy's mirrors are an `emptyDir`, a cache rebuilt from the Git host.
  `gitMirror.persistence` keeps them across restarts; with several api replicas
  that claim needs `ReadWriteMany`.

## Migrations

Each service applies its own migrations at startup, and concurrent runs are
serialized, so a rolling upgrade is safe. A separate pre-upgrade Job (the
approach `docs/LOCAL_DEVELOPMENT.md` recommends for tighter control) would need
a migrate-only command, which the services do not have yet.

## Upgrade

`helm upgrade magentos deploy/kubernetes/magentos -f my-values.yaml
--set image.tag=<release>`. The chart's `appVersion` is the release it was cut
with, and is the default tag.

## Limits

- Sign-in providers come from a file: provide it as a Secret with
  `providers.toml` in `identity.providers.existingSecret`.
- NATS is one replica (JetStream's store has one writer).
- OpenBao (docs/SECRETS.md) is not deployed by this chart.
- CI runs `helm lint`, renders the chart, and validates it with kubeconform.
