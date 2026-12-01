# Analytics is a separate service

Measures over tasks, attempts, runners, and cost (for dashboards, cost
tracking, SLOs, exports, and placement) live in `magentos-analytics`, a
microservice with its own database (`magentos_analytics`) that learns from
the control plane's events, like `magentos-identity`. It never reads the
control plane's database, and the control plane works without it: a consumer
that cannot reach it falls back to its defaults.

## Considered Options

- Queries in `magentos-storage`: quickest, but analytical scans would compete
  with leases and claims on the coordination store, and every new measure
  would change the control plane.
- An external BI stack only: no estimates for placement, and no tenant
  scoping on the access tokens.
