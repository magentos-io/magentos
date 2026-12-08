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

`docker compose up --build` also starts the `web` service: the same console in
its own nginx container (`web-server` target of the `Dockerfile`, config in
`web/docker/nginx.conf`), on http://127.0.0.1:8081/. It forwards `/v1`,
`/healthz`, and `/readyz` to the `api` service, so the browser still talks to
one origin and no CORS setting is needed.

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
reloads on every save and forwards `/v1` and `/identity` to the API:

```bash
cd web
npm ci
npm run dev          # http://localhost:5173
```

Set `MAGENTOS_API_URL` to forward to another API. The browser talks to one
origin, so `MAGENTOS_CORS_ALLOWED_ORIGINS` is not needed. To sign in through
an identity provider from the development server, let it receive sign-ins:
`MAGENTOS_CONSOLE_URL=http://localhost:5173` for the identity service.

## Signing in

Once the deployment has an [identity provider](IDENTITY.md#signing-in), the
console offers *Continue with* each one. It sends the browser there with a
PKCE challenge, and the identity service sends it back to `/auth/callback`
with a one-time code. The console redeems it in cookie mode: the access token
is kept in memory only, and the session token in an `HttpOnly;
SameSite=Strict` cookie scoped to `/identity/v1`, which no script can read.
Before the access token expires, when the page loads, and after an answer of
`401`, the console trades the cookie for a new one; when the session has
ended, it returns to the sign-in screen. *Sign out* ends the session at the
identity service.

Until then, the console asks for a token and checks it with `GET /v1/me`
before keeping it. Use the operator token, `MAGENTOS_OPERATOR_TOKEN`. An agent
token works too and shows only what its project's agent may read; the change
log, agent names, and every action are then hidden. The token is kept in the
tab's `sessionStorage`: closing the tab signs out, and an answer of `401`
returns to the sign-in screen. The pages the API serves
carry a Content-Security-Policy that allows no script, style, font, or
connection from another origin. Who acts is the token's holder (see
[Who acts](API.md#who-acts)).

## Screens

| Screen | Keys | What it shows |
| --- | --- | --- |
| Overview | `g o` | What needs you (stuck and silent leases, changes to approve, failed and blocked tasks, each with its action); active and stuck leases, the review queue, stale changes; claims and proposals per day or hour; open tasks by state; the live events of the stream |
| Tasks | `g t` | Every task of the project, filtered by state and searched by title or ID. *New task* (also in the palette and the organization's *Create*) opens a panel that creates a ready task from an open issue of the repository's tracker, linked to it, or from a description typed there: base at the default branch's head or a given commit, an optional task to wait on, `requires.*` tags with the agents that match them, and a priority. *Create & another* keeps the panel open; operator token only |
| Task | `↵` on a task | Its description and priority, with *Edit* to change them and the title; properties, the lease timeline read back from the change log (one bar per epoch, renewals as gaps, the TTL left dashed), tags, its placement (what it requires, and the agent the [planner](PLACEMENT.md) reserved it for, with the cost term by term), changes with why each one that did not land stopped (the rejection note, the failed checks, or the worker's outcome), history, the diff of the latest change, and its evidence (checks, approvals, pull request) |
| Changes | `g c` | The review queue, oldest first, by Open, Stale, Integrated, Rejected; the selected change with its pull request, checks, approvals, and history, its diff below, and `a` to approve or `x` to reject it |
| Change log | `g l` | Every write with its actor, transaction, and request; filters by actor kind, table, and resource; new commits arrive at the top, `Space` pauses; the selected entry shows its row before and after; export as JSONL |
| Task graph | `g g`, sidebar *Tasks › Graph* | Repositories, their tasks, and the tasks' changes, laid out by ELK in a Web Worker |
| Agents | `g a` | One card per agent of the organization's projects, filtered by project: what it is doing (working, silent, lease expired, awaiting review, idle, disabled), linked to the task or change, its harness and model, its tags, and how many of its tokens still work; *New token* and *Disable* on each. *Enroll agent* (also in the palette and the organization's *Create*) opens a panel that reuses or registers an agent with its `requires.*` tags, issues a token that expires, and shows the files to paste, the token once: `.magentos/agents/<name>.env` and a starting `.magentos.toml` for `magentos run`, or `.env` and `.mcp.json` for a harness on MCP; below, the runner hosts its agents run on, with their capacity, busy slots, what they accept, and the project's placement strategy; operator token only |
| Code | `g r` | A repository's directories and files, read from its Git host at one commit: pick a repository, name a branch or a commit, click through the tree, read a file with numbered lines. A change's detail links to the code at its result; operator token only |
| Connections | `g n` | The accounts Magentos reads Git hosts through; *Connect GitHub* authorizes at GitHub and returns to the console; each GitHub connection lists the repositories it reaches and registers one in a click; operator token only |
| Organization | `g h` | The organization's home: what needs someone across its projects (stuck or silent leases, changes to approve, failed or blocked tasks, changes in review), each card opening the first project concerned; its projects with their repositories, open tasks, agents working, and lease cap; how far its setup went; the latest commits of the stream. Each unfinished step of the setup list, *New project* on the Projects card, and the entries of *Create* open a side panel over the screen: connect GitHub, create a project and register the repositories its connection reaches with their approvals and merge method (the same form as the wizard's project step), register more in a project, enroll an agent, or add the organization's secrets. *Create* also leads to the setup wizard and to a new task |
| Setup | palette, *New organization…* | A wizard from nothing to a working agent: create an organization; connect GitHub on its behalf (the browser goes to GitHub and the callback returns to the wizard, which keeps its progress in the tab), or go on without a connection; create a project, register repositories the connection reaches, and set their approvals and merge method; enroll an agent and copy its `.env` and `.mcp.json`. Each step names its CLI command, and a retry creates nothing twice; operator token or an administrator |
| Members & groups | `g m` | The organization's group tree and the people of the selected group, with *Include nested groups* to add those of the groups under it, or *Everyone* for every person the deployment knows; each row shows the account's status (invited, active, disabled) and the groups that hold the person. *Invite people* invites a pasted list of addresses and adds each to a group, waiting the few seconds the control plane's copy of a new account takes; *New group*, *Rename*, *Move…*, and *Delete* shape the tree, *Add people* and *Remove* change memberships, and *Disable account* stops a person's sign-ins for good. Each write names its CLI command; reading needs a person's or the operator's token, writing an administrator's |
| Project settings | `g p`, sidebar *Project › Settings* | The project's name and lease cap; its repositories' approvals, merge method, and connection, with *Register repositories* opening the same side panel as the organization's home; its secrets and those it inherits from its owner, added and replaced without ever showing a value; its tags; and, in the danger zone, moving it to another organization after a preview of what it detaches, and deleting it after a list of what goes. Each write asks first and names its CLI command; operator token only |
| Secrets | `g k` | The organization's secrets, which every project it owns passes to its agents, added, replaced, and deleted without ever showing a value; the signed-in user's own when they own projects; and each project's own secrets, with those that override an organization secret of the same name and a link to its settings. Each write asks first and names its CLI command; an administrator's (`io.magentos.secret.manage`) |
| Dead letters | `g d` | The deliveries the worker gave up on, newest first, by destination: the event, the task or change it concerns (linked), its attempts, and its last error; *Retry* sends one back with a fresh set of attempts after a confirmation that names the CLI command. The outbox is not in the change log, so the list is read again every minute, on focus, and with *Refresh*; the sidebar shows how many there are; an administrator's (`io.magentos.delivery.manage`) |
| Shell | `g x` | A terminal running `bash` with the `magentos` command line, signed in with your token, in a container; only where the deployment builds and turns it on ([SHELL.md](SHELL.md)); operator token only |
| Account & token | `g s` | The session, the user label, the operations catalog, and the token's capabilities |

`Ctrl K` opens the command palette (the sidebar's pages, tasks, changes, sign out), `Ctrl B`
folds the sidebar, `j` and `k` move in lists, `↵` opens, `r` releases the
selected lease, and on Changes `a` approves and `x` rejects the selected
change. Filters, tabs, periods, and selections are in the URL, so a
link shows what its sender saw.

The sidebar groups the screens by scope, under the organization switcher:

- **Project**: the project picker (the organization's projects, or every
  project the token reads with *All projects*), then Overview, Tasks (its
  sub-menu holds the Graph), Changes, Runners (for whoever may watch
  attempts), Code, and Settings (its sub-menu leads to Repositories, Secrets,
  Tags, and the Danger zone).
- **Organization**: its Overview (the home), Members & groups, Agents with
  what each is doing, Git connections, and Secrets.
- **Operations**: the Change log, Dead letters, and the Shell.

Each section folds from its title, and a sub-menu opens with its page or
from the chevron on hover; the folding, the organization, and the project
are remembered in the browser. A caller sees only what its token may open,
and a section with nothing in it is left out. The palette lists the same
pages, named by section (*Project · Settings · Secrets*).

## Connecting GitHub and reading code

*Connect GitHub* asks the API to start an OAuth authorization as the web
client, then sends the browser to GitHub. GitHub returns to
`<console origin>/oauth/callback`, a page that hands the one-time `state` and
`code` to the API; the API exchanges them for a token and keeps it encrypted.
No token reaches the page. Connections, the
setup wizard, and the side panels of the organization's home and of Project
settings have the organization own the connection, so each of its projects can
use it. The callback returns to the wizard when it started there,
else to the screen that started (Organization, Project settings, or
Connections), which the tab remembers in `sessionStorage`.

This needs the web OAuth App described in
[Connections](CONNECTIONS.md#web-console): its callback must be exactly
`<console origin>/oauth/callback`, and the API needs
`MAGENTOS_OAUTH_GITHUB_WEB_CLIENT_ID`, `..._CLIENT_SECRET`, and
`..._REDIRECT_URI`. Without them the button answers with what is missing. The
session lives in the tab's `sessionStorage`, which survives the trip to GitHub
and back in the same tab.

The Code screen asks the API for one directory or one file at a time
([Reading a repository's code](API.md#reading-a-repositorys-code)); nothing is
cloned or stored. The first read resolves a branch to a commit and shows it
(`@ a1b2c3d`); every click after reads that commit, so the files belong to one
tree even if the branch moves. *Latest* reads the branch again. A file over
1 MiB, or one that is not text, is described instead of shown, and links and
submodules are listed but never opened. Only the lines in view are drawn, so a
large file stays quick.

## Acting safely

Each action comes from `magentos_ops::CATALOG`, the catalog the CLI and the TUI
use, and is offered only when `GET /v1/me` lists its capability. Its danger
level decides how the console asks:

- **Safe** (set or remove a tag) runs at once; the toast offers *Undo*, which
  runs the inverse operation.
- **Confirm** (release a lease) asks first, with focus on *Cancel*. The release
  carries the epoch the screen shows, so a lease claimed since then is not
  released: the API answers `STALE_LEASE`.
- **Confirm** (approve or reject a change) also takes an optional note for the
  record, says where the approvals stand once yours is added, flags the action
  as an intervention (the pilot counts how often an operator steps in per
  change merged), and shows the `magentos changes approve` command that makes
  the same request. The answer is the change's new integration, which replaces
  the one on screen; the worker merges once its checks pass and the policy has
  its approvals.
- **Confirm** (create a task) sends `POST /v1/tasks`, then a tag per
  requirement and the dependency, each under a key derived from the click's,
  so *Retry* after a failure partway replays what landed and sends the rest.
  The form stays frozen until it succeeds or is discarded. An issue that
  already feeds a task is refused by the API, and the panel says so.
- **Confirm** (requeue a failed or blocked task, `e` on the task) takes the
  attempts to add, 1 to 10, shows the budget it leaves (`1/3 → 1/4`), and is
  also an intervention.
- **Destructive** (delete a task, disable an agent) fetches what goes with the
  target when the dialog opens, names it (for an agent, the tokens that stop
  working), and waits for the task's short ID or the agent's name to be typed.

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
queries it touched as stale (tasks and leases, changes and their checks and
verdicts, tags, agents, projects, repositories, organizations, secrets), and those refetch; nothing polls. A change's diff is
the exception: its base and result never move, so it is read once. The stream
needs the operator token.

## Not in the API yet

Some parts of the [layouts](https://claude.ai/artifact/YRJ7aSL5Z4E89HLQpTe7fs)
need data the API does not serve. The console marks them *Planned* rather
than inventing it:

- a run's agent log;
- a pilot report with lead times against a baseline, so the overview charts
  claims and proposals from the change log, and changes by outcome.

## Needs you, and Wait

The Overview lists what waits on the operator, most urgent first and oldest
first within a kind, worked out from the tasks and changes it already read
(the same list as the TUI's):

| Kind | When | Offered |
| --- | --- | --- |
| stuck | a claimed or running task whose lease expired | Release |
| silent | the lease still holds, but its holder let the time to renew pass (the last third of the duration granted) | Release, Wait |
| approve | a change whose checks passed | Approve… (opens the change) |
| failed, blocked | a task out of attempts, or waiting on something outside the agents' reach | Requeue |
| review | a change still proposed or validating | Review (opens the change) |

*Wait* hides a silent lease until it lapses, then any agent may claim the task.
It is the operator's note to themselves, kept in this browser's
`localStorage` by task and epoch: the API does not know of it, and another
operator, or another browser, still sees the agent as silent. A later lease on
the same task is not hidden, and the toast offers *Undo*.

## Not in the console yet

The API serves these and [the TUI](TUI.md) offers them; the console does not
yet:

- task dependencies (`GET /v1/dependencies`), so the graph shows ownership
  only and still marks them *Planned*, and adding or removing one on an
  existing task (a new task may wait on one);
- the intervention report and the dead letters;
- importing several tracker issues at once, and the catalog of organisations,
  users, groups, and creating projects and repositories (a project's settings
  are on Project settings).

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
| `crates/server/magentos-api/src/console.rs` | Serves `web/dist` with the `console` feature |

## Runners

The **Runners** screen (`/runners`, for whoever has
`io.magentos.attempt.watch`) shows what each agent is doing as its runner
reports it: task, phase, round, tokens, and when it last printed something.
Idle and draining agents are listed too, and hosts with their load for
administrators. Selecting a task shows its output as it is written, the
messages sent to it and whether each was delivered, a box to send one, and
**Stop**, which releases the lease. These come from the attempt streams, not
the change log.
