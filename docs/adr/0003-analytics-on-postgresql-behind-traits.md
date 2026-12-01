# Analytics stores facts in PostgreSQL, behind traits

Analytics keeps raw events, facts, and rollups in PostgreSQL, the database
every deployment already runs, with row-level security as a second tenant
guard. Projections write through a `FactStore` trait and metrics read
through a `QueryEngine` trait, so a columnar store such as ClickHouse can
replace those two implementations when volume demands it, without touching
sources, projections, or the semantic layer.

## Considered Options

- ClickHouse from the start: built for this, but one more stateful component
  to run before any deployment needs it.
- TimescaleDB: continuous aggregates for free, but an extension every
  PostgreSQL in the deployment would need.
