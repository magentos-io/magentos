# Architecture

Magentos is a control plane for AI coding agents working in existing Git
repositories: it coordinates tasks, leases, isolated execution, evidence, and
policy-controlled Git integration.

This page is the map. The picture is not kept here: **it is drawn from the code
when you ask**, so it cannot be older than the code (see
[ADR 0008](adr/0008-architecture-docs-are-served-from-source.md)).

## See it

```bash
cargo xtask docs serve            # http://127.0.0.1:7878, follows your edits
cargo xtask docs build            # one HTML file, the model and diagrams, in target/architecture
cargo xtask docs graph crates     # a view as Mermaid on stdout; --dot for Graphviz
cargo xtask docs model            # the model as JSON
```

`serve` listens on loopback only, is read-only, and rebuilds the model when a
file it reads changes: save a `Cargo.toml` or `compose.yaml` and the open page
updates within a couple of seconds. `build` writes a snapshot you can send to
someone with no checkout. Nothing either produces is committed.

| View | Shows | Read from |
|---|---|---|
| Crates | every crate by layer and the dependencies between them, with the rules the architecture test holds | `cargo metadata`, `xtask/src/layers.rs`, `xtask/tests/architecture.rs` |
| Runtime | services, start order, the addresses they are given, databases, volumes, the crate each image runs | `compose.yaml` and the Dockerfiles |
| Events | event types by aggregate, the JetStream stream, its publishers and consumers | `io.magentos.<aggregate>.<event>.v<n>` literals in production source, `docs/events`, the annotations |
| API | routes by resource, and the operations catalog the clients share | the `.route(...)` calls of the router files, `magentos-ops` |

Click a box for what it is, what it uses, what uses it, and the facts the code
states about it. Click a lane's name for the layer's note. `/` searches, and
the address bar records the view and the selection.

## The shape, in words

**Layers.** Crates sit in `crates/<layer>/<package>/`, and
`xtask/tests/architecture.rs` enforces how the layers may depend on each other:

- `core` is pure and does no I/O; every other crate may use it.
- `server` is the control plane and owns its PostgreSQL database. Nothing
  depends on `magentos-api`.
- `identity` and `analytics` are services with a database of their own. They
  learn about the control plane from events, and nothing depends on them.
- `front-ends` are clients of the REST API and never touch a database.

**Runtime.** `api` serves the REST API, the web console, and the Git proxy, and
forwards `/identity` and `/analytics`. `worker` drains the outbox. One
PostgreSQL server holds three databases: `magentos`, `magentos_identity`, and
`magentos_analytics`. NATS with JetStream carries the events. OpenBao, MinIO,
the shell, and the MCP adapter are opt-in Compose profiles.

**Events.** A command's state changes and its events commit together; the
worker publishes them from the outbox to one stream. Identity, analytics, and
the worker read it with durable consumers. The Events view shows which
subjects each reads, from the code.

**Trust.** The identity service alone holds credentials and signs access
tokens; every other service verifies them against its cached keys. See
[Identity](IDENTITY.md). The control plane decides what a caller may do, from
the roles they hold on organizations and projects. See
[Authorization](AUTHORIZATION.md).

More: [API](API.md), [Analytics](ANALYTICS.md), [Secrets](SECRETS.md),
[Runner](RUNNER.md), [Placement](PLACEMENT.md), [Git proxy](GIT_PROXY.md),
[Shell](SHELL.md), the [decisions](adr/), and the [glossary](../GLOSSARY.md).

## What is extracted, and what is written

Structure is **extracted**: crates, layers, dependencies, services, databases,
routes, event types. Only [`annotations.toml`](architecture/annotations.toml)
is written by hand: a sentence on what each part is for, and the stream's
publishers and consumers.

The explorer reports disagreements as **warnings**: a part the notes lack, a
note for something gone, a broken document link, or a consumer or publisher
the source no longer matches. A warning never fails a build; the code changes
faster than the prose.

The model keeps **names only**: no environment value and no database
credential from Compose reaches it.

## Keeping it current

| You change | Do |
|---|---|
| add a crate | place it in `xtask/src/layers.rs`; add `[crates.<name>]` |
| add a Compose service or database | add `[services.<name>]` or `[databases.<name>]` |
| add an event aggregate | add `[events.<aggregate>]`; quote a dotted name: `[events."a.b"]` |
| change a durable consumer or publisher | change its `[[consumers]]` or `[[publishers]]` entry |
| add a view | add a module in `xtask/src/docs/` that fills the `Model`, and call it from `build_model`; the viewer needs no change for lanes or lists |

## What it does not see

- Event types built with `format!`, and inline unit tests.
- Routes registered other than by a `.route("path", get(handler))` call.
- Which route an operation calls: the catalog records no method or path, so the
  two are listed side by side.
- What is running: it reads the working tree, not a deployment.
- How it is deployed: [`deploy/`](../deploy/README.md) holds the Compose, Helm, and Terraform for each target, described in [Deployment](DEPLOYMENT.md); the explorer does not read them.

The proposal in [`idocs/`](../idocs/) predates the code; this page and the
explorer supersede its architecture chapter.
