# Web console

The web console is the operator's view of Magentos in a browser: what needs
attention, the review queue, every write in the change log, and the actions
the operations catalog allows, live from the change log stream. It is the
browser sibling of [`magentos tui`](TUI.md) and follows the same rules: it
renders and asks, and the API decides.

It lives in [`web/`](../web) and is built with React 19, TypeScript, Vite,
Tailwind CSS v4, and shadcn/ui components (Radix primitives). TanStack Router
holds each screen's state in the URL, TanStack Query caches reads, TanStack
Table and Virtual draw the long lists, Recharts the charts, React Flow and ELK
the graph, and cmdk the command palette.

Node is only a build tool. In production `magentos-api`, built with its
`console` feature, serves the files from its own origin, so there is nothing
else to deploy and no CORS to configure.

## Run it

### With the API image

The Docker image builds the console and serves it on the API's port:

```bash
docker compose up --build
# open http://127.0.0.1:8080/
```

### From source

Build the console once, then run the API with the `console` feature. A debug
build reads `web/dist` from disk, so rebuilding the console needs no API
restart; a release build embeds it.

```bash
cd web && npm ci && npm run build && cd ..
cargo run --package magentos-api --features console
```

Without a build, console paths answer `503` with the commands above. `/v1`,
`/healthz`, and `/readyz` are never the console's.

### While working on the console

Run the API as usual on port 8080, then the Vite development server, which
reloads on every save and forwards `/v1` to the API:

```bash
cd web
npm ci
npm run dev          # http://localhost:5173
```

Set `MAGENTOS_API_URL` to forward to another API. The browser talks to one
origin, so `MAGENTOS_CORS_ALLOWED_ORIGINS` is not needed.

## Signing in

The console asks for a token and checks it with `GET /v1/me` before keeping
it. Use the operator token, `MAGENTOS_OPERATOR_TOKEN`. An agent token works too
and shows only what its project's agent may read; the change log, agent names,
and every action are then hidden.

The token is kept in the tab's `sessionStorage`: closing the tab signs out,
and an answer of `401` returns to the sign-in screen. The pages the API serves
carry a Content-Security-Policy that allows no script, style, font, or
connection from another origin. Settings can name the user the operator acts
as; it is sent as `X-Magentos-User`, a label for the change log only (see
[User label](API.md#user-label)).

## Screens

| Screen | Keys | What it shows |
| --- | --- | --- |
| Overview | `g o` | Active and stuck leases, the review queue, stale changes; claims and proposals per day or hour; open tasks by state; the live events of the stream |
| Tasks | `g t` | Every task of the project, filtered by state and searched by title or ID |
| Task | `↵` on a task | Properties, the lease timeline read back from the change log (one bar per epoch, renewals as gaps, the TTL left dashed), tags, changes, and history |
| Changes | `g c` | The review queue, oldest first, by Open, Stale, Integrated, Rejected; the selected change with its history |
| Change log | `g l` | Every write with its actor, transaction, and request; filters by actor kind, table, and resource; new commits arrive at the top, `Space` pauses; the selected entry shows its row before and after; export as JSONL |
| Task graph | `g g` | Repositories, their tasks, and the tasks' changes, laid out by ELK in a Web Worker |
| Settings | `g s` | The session, the user label, the operations catalog, and the token's capabilities |

`Ctrl K` opens the command palette (pages, tasks, changes, sign out), `Ctrl B`
folds the sidebar, `j` and `k` move in lists, `↵` opens, `r` releases the
selected lease. Filters, tabs, periods, and selections are in the URL, so a
link shows what its sender saw.

The project comes from the header. An operator with several projects picks
one; the choice is remembered in the browser.

## Acting safely

Each action comes from `magentos_ops::CATALOG`, the catalog the CLI and the TUI
use, and is offered only when `GET /v1/me` lists its capability. Its danger
level decides how the console asks:

- **Safe** (set or remove a tag) runs at once; the toast offers *Undo*, which
  runs the inverse operation.
- **Confirm** (release a lease) asks first, with focus on *Cancel*. The release
  carries the epoch the screen shows, so a lease claimed since then is not
  released: the API answers `STALE_LEASE`.
- **Destructive** (delete a task) fetches what goes with the task when the
  dialog opens, names it, and waits for the task's short ID to be typed.

Each intent gets one idempotency key, `web-<operation>-<uuid>`, made when the
dialog opens or the user commits, and reused on every retry of that intent.
When the API cannot be reached, the outcome is unknown and *Retry* sends the
same key, so the action cannot run twice. The key also goes as
`X-Request-Id`, so the change log's `request_id` names the click.

## Live updates

The console follows `GET /v1/logs/stream` once for all screens. A browser's
`EventSource` cannot send a bearer token, so it reads the stream with
`@microsoft/fetch-event-source`, which resends `Last-Event-ID` after a drop:
the API replays every commit after it, and the change log screen says how long
the stream was down and how many commits were replayed. Each commit marks the
queries it touched as stale (tasks and leases, changes, tags, agents), and
those refetch; nothing polls. The stream needs the operator token.

## Not in the API yet

Some parts of the [layouts](https://claude.ai/artifact/YRJ7aSL5Z4E89HLQpTe7fs)
need data the API does not serve. The console marks them *Planned* rather
than inventing it:

- diffs of a change, and a run's agent log;
- evidence (checks observed on the result commit), and the integrate and
  reject actions;
- task dependencies and the critical path, so the graph shows ownership;
- a pilot report with lead times against a baseline, so the overview charts
  claims and proposals from the change log, and changes by outcome.

## Types shared with Rust

The console never declares an API type by hand. `cargo test --package
magentos-contracts` writes the TypeScript of every response it reads to
`web/src/gen/` with [ts-rs](https://github.com/Aleph-Alpha/ts-rs), and `cargo
test --package magentos-ops` writes the operations catalog to
`web/src/gen/ops.ts`. Both run in `cargo test --workspace`. After changing a
contract, run the tests and commit `web/src/gen`; CI fails when it drifts.
Files there are generated: do not edit them.

`.cargo/config.toml` sets where ts-rs writes and maps `i64` to `number`, since
every integer the API sends fits in a JSON number.

## Checks

```bash
cd web
npm run lint         # Biome
npm run typecheck
npm test             # Vitest
npm run build
```

`cargo clippy --package magentos-api --features console --all-targets -- -D warnings`
and `cargo test --package magentos-api --features console --lib console` cover
the serving side.

## Code layout

[`web/README.md`](../web/README.md) maps every folder of `web/src/`, the
direction dependencies take between them, and where a new file goes.

| Path | Holds |
| --- | --- |
| `web/src/app/` | Router, global styles, and the shell (sidebar, command palette) |
| `web/src/features/` | One folder per screen |
| `web/src/components/` | Parts several screens share, the operation dialogs, and the `ui/` primitives |
| `web/src/workspace/` | The signed-in caller, their capabilities, and the current project |
| `web/src/api/` | The API client and error envelope, queries and their keys, the change log stream, the session, idempotency keys |
| `web/src/domain/` | Pure helpers reading API data (status, formats, buckets, lease spans, descriptions), each with tests |
| `web/src/gen/` | Generated from Rust; never edited |
| `crates/magentos-api/src/console.rs` | Serves `web/dist` with the `console` feature |
