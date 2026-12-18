# Secrets are sealed at rest and on the wire

A secret's value should be unreadable to whoever holds only a database dump, a
vault snapshot, an access log, a stolen token used from another machine, or a
runner's disk.

## Decision

- At rest, values are sealed under a per-organisation key held by OpenBao
  Transit before they reach the vault's key-value store, bound to their name
  and version. Deleting the key erases every copy, backups included.
- On the wire, a parcel is sealed to an ephemeral key the runner makes for the
  attempt and certifies with its enrolled host key. Dispatches are sealed to
  the API's published intake keys and signed by the host.
- On the runner, secrets live in memory only and never in the cache. Every
  cache entry is encrypted under a key the server grants to the host.
- Before a push, the runner refuses a change that contains a delivered value.

## Consequences

An agent token used from an unenrolled machine receives no secrets.
`checks` exposure stays hygiene, not a boundary.
