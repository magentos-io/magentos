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

The console is the **Atelier**: a light theme, magenta accent, where each
agent is a character whose pose follows what it does. The sidebar holds the six
screens where the work happens, then three sections, **Project**,
**Organization**, and **Activity**, each page in one place only, and *Your
account* at its foot. Pages about the same thing share one entry and show as
its tabs under the header: *Agents* holds Capacity and the enrolled agents,
*Members and roles* holds members and roles, *Project settings* holds the
settings and the tests and reviews, *History* holds every change and the change
log. A section folds; Activity starts folded, and the section of the page shown
stays open. A screen titles its page; a page of a section shows where it sits
(`Organization › Members and roles`), and a task's page the way back to Tasks.

| Screen | Keys | What it shows |
| --- | --- | --- |
| Atelier | `g o` | A live line (how many agents work, how many need you, how many changes wait for review) with *Help* and *Review*; the team's week (changes integrated, share of decided changes integrated, first-try and no-stale badges); one card per agent with its character, phase, the four steps of its attempt (Prepare, Code, Check, Publish), host, model, round, tokens, and level, with *Talk* and *Pause*; *Your move* (stuck and silent leases, changes to review, failed and blocked tasks, firing alerts); and what just happened, from the change log. A card opens the agent's panel: its live output, the messages sent to it, a box to send one, *Pause*, and *Release the task* |
| Discussions | `g u` | One conversation per agent, with its output in blocks, the messages you sent (queued, delivered, or not delivered), quick replies, and the box that sends one; beside it the task, its steps, *Pause after this task*, and *Release*. Whoever has `io.magentos.attempt.watch` |
| Tasks | `g t` | A board: To do, In progress, To review, Done, filtered by All, Running, or Needs attention, and searched by title or ID. *New task*, in the header (also in the palette), opens a panel that creates a ready task from an open issue of the repository's tracker, linked to it, or from a description typed there: base at the default branch's head or a given commit, an optional task to wait on, `requires.*` tags with the agents that match them, and a priority |
| Task | `↵` on a task | Its description and priority, with *Edit*; properties, the lease timeline read back from the change log, tags, its placement (what it requires, and the agent the [planner](PLACEMENT.md) reserved it for, with the cost term by term), changes with why each one that did not land stopped, history, the diff of the latest change, its evidence, and an *Insights* tab (`4`) with its attempts, typical duration, tokens, and cost beside the project's 30-day average, how its attempts ended, where their time went, and its checks, when [analytics](ANALYTICS.md) runs |
| Reviews | `g v` | The changes waiting on a decision, oldest first, one card each: the task, the agent, the branch, lines added and removed, its checks; *See the diff*, *Send back* (reject), and *Integrate* (approve) |
| Agents | `g y`, `g a` | *Capacity and placement*: the model accounts the agents use, grouped by harness and model, with the month's tokens and spend when analytics runs; the placement strategy (Fastest start, Affinity, Pack, Spread, Balanced), what the planner would do now under each, and *Apply*; the machines with their CPU and memory load, their slots, free capacity, and repositories already cloned, and whether each is trusted to receive secrets (its identity key, with *Trust* and *Stop trusting*). *Enrolled agents and tokens* (`g a`): one card per agent with what it is doing, its harness and model, its tags, how many of its tokens still work, and the switches *Takes tests* and *Reviews changes* that opt it in to verification work; *New token* and *Disable* on each; *Enroll agent* issues a token and shows the files to paste; the runner hosts below. Operator token or an administrator |
| Insights | `g i` | What is going on now, pushed by analytics' live stream within a second or two: attempts running (each with its phase, duration, tokens, and cost, and *Silent* when its lease went unrenewed), tasks waiting, busy runner slots, the last 15 minutes, and alerts firing; when the stream is refused, it says so and the rest refreshes every minute. Then the last seven days against the seven before: attempt success, typical and long attempt durations, wait before pickup, changes shipped, tokens per change, cost per change. A figure opens (`?kpi=`) into the same figure cut by agent, harness, model, or repository (`?by=`), the worst first, each against the week before; for the success rate it also shows how attempts ended (integrated, expired, released) and the checks that fail. Then the alert rules with where each stands. Without the [analytics service](ANALYTICS.md) it says so and shows nothing else |

The sections lead to:

| Page | Keys | What it shows |
| --- | --- | --- |
| **Project** · Code | `g r` | A repository's directories and files, read from its Git host at one commit; operator token only |
| Inventory | `g e` | The skills agents load, the instructions they always receive, and the guardrails that bound them, listed, assigned, and created |
| Project settings | `g p` | The project's name and lease cap; its repositories' approvals, merge method, and connection; its secrets and those it inherits from its owner, added and replaced without ever showing a value; its environments (what agents may read of each, their history with rollback, and the changes agents proposed that wait for approval) and variables, the environment each repository's agents run with, and its sync links to GitHub (plan, run, delete); its tags; and, in the danger zone, moving it to another organization and deleting it. Each write asks first and names its CLI command; operator token only |
| Project settings › Tests and reviews | palette | What a change must pass before it integrates: tests, agent reviewers, containers |
| **Organization** · Members and roles › Members and groups | `g m` | The organization's group tree and its people; *Invite people*, groups, memberships, and *Disable account*. Reading needs a person's or the operator's token, writing an administrator's |
| Members and roles › Roles and access | `g z` | The authorization center ([AUTHORIZATION.md](AUTHORIZATION.md)): *People* says, for one person, which roles they hold, where, and why (everyone's viewer, an administrator's account, a project they own, a binding, a group's binding), and for each permission the grant that allows it or that none does; *Roles* lists the predefined and custom roles and defines, edits, and deletes the custom ones; *Who holds what* lists the bindings, gives a role, and takes it back. Reading needs a person's or the operator's token, writing `role.manage`. The permissions come from `web/src/gen/permissions.ts`, which `cargo test -p magentos-contracts` writes |
| Organization profile | `g h` | The organization's home: what needs someone across its projects, its projects, how far its setup went, and the side panels that connect GitHub, create a project, register repositories, enroll an agent, or add secrets |
| Connections | `g n` | The accounts Magentos reads Git hosts through; *Connect GitHub*; operator token only |
| Secrets | `g k` | The organization's, the user's, and each project's secrets, never showing a value; an administrator's (`io.magentos.secret.manage`) |
| **Activity** · History › Every change | `g c` | Every change by Open, Stale, Integrated, Rejected, with its pull request, checks, approvals, history, and diff; `a` approves and `x` rejects |
| Task graph | `g g` | Repositories, their tasks, and the tasks' changes, laid out by ELK in a Web Worker |
| History › Change log | `g l` | Every write with its actor, transaction, and request, filtered, live, and exported as JSONL |
| Dead letters | `g d` | The deliveries the worker gave up on, with *Retry*; an administrator's (`io.magentos.delivery.manage`) |
| Shell | `g x` | A terminal with the `magentos` command line, where the deployment turns it on ([SHELL.md](SHELL.md)) |
| Your account | `g s` | The session, the user label, *My preferences*, *Connected apps* (the programs you let act as one of your agents, such as an MCP client, each with *End*; a signed-in person's own, see [Connected clients](IDENTITY.md#connected-clients)), the operations catalog, and the token's capabilities; at the sidebar's foot |
| Setup | palette | The wizard from nothing to a working agent |

### Addresses, navigation, and what needs you

Addresses name their scope and nest tabs under their entry:
`/o/<organization-id>/p/<project-id>/agents/capacity` for a page of a project,
`/o/<organization-id>/members/roles` for one of an organization, `/account` for
your own. The address decides which organization and project the console shows,
so a link opens what its sender saw; the old flat addresses (`/tasks`,
`/capacity`, `/access`, …) still open and are rewritten. Every page is declared
once in `web/src/app/manifests.ts` ([ADR 0013](adr/0013-the-console-is-a-manifest-driven-map-with-scoped-addresses.md)).

On a phone the sidebar becomes a **bottom bar** of the entries you pinned, with
*More* for the rest. *Edit navigation*, at the foot of the sidebar, pins up to
four entries, hides the ones you do not use, and reorders each section; it is
kept in this browser. The page itself never scrolls: the sidebar and the main
column scroll on their own, inside a frame of the window's height.

The bell in the header lists what waits on you, from any page, and lets you
answer in place: write to a silent agent or *Wait for it*, *Approve* or *Reject*
a change. The count also leads the browser tab's title. *Notify me when this tab
is hidden* (off until you turn it on) shows a browser notification for each new
need while you are on another tab.

The console keeps the lists it last showed (the caller, projects, organizations,
and one project's tasks, changes, agents, and repositories) in the browser, per
user, for a day or until the next deploy, and paints them at once on a reload
before refreshing. Nothing else is kept, and signing out removes it.

The organization and project switcher, at the top of the sidebar, lists the
organizations and their projects, filters them as you type, and offers
*New project* (a name, its repositories, then the commands that start its
first agents) and *New organization*. The sidebar shows what waits in each
screen: agents that need you on Discussions, open tasks, changes to review,
and firing alerts; and, at its foot, the week's deliveries.

`Ctrl K` opens the command palette (every screen, section page, and tab, *New
task*, *Enroll agent*, tasks, changes, sign out). Filters and selections are
in the URL, so a link shows what its sender saw. A caller sees only what its
token may open.

### Derived, not invented

The design shows figures the API does not keep. The console derives them, or
leaves them out:

- an agent's **level** is one per three of its changes integrated, and its
  rank (Apprentice, Journeyman, Artisan, Master) follows the level;
- the **week** counts the changes proposed in the last seven days;
- **spend** and **tokens** per model account come from analytics'
  `usage.cost` and `usage.tokens`, and are left out without analytics;
- model-account quota windows and limits are not shown: nothing reports them.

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
- model-account quota windows and their limits.

## Needs you, and Wait

The Atelier's *Your move* and the organization's home list what waits on the operator, most urgent first and oldest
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

`cargo xtask check` covers the serving side: its clippy and test runs turn
the `console` feature on with the others, in one run
([ADR 0013](adr/0013-build-strategy.md)). On its own:
`cargo test --workspace --features magentos-api/console --lib console`.

## Code layout

[`web/README.md`](../web/README.md) maps every folder of `web/src/`, the
direction dependencies take between them, and where a new file goes.

| Path | Holds |
| --- | --- |
| `web/src/app/` | Router, the manifests of every page, widgets, preferences, global styles, and the shell (sidebar, bottom bar, switcher, create dialog, command palette, attention inbox) |
| `web/src/features/` | One folder per screen |
| `web/src/components/` | Parts several screens share, the operation dialogs, and the `ui/` primitives |
| `web/src/workspace/` | The signed-in caller, their capabilities, and the current project |
| `web/src/api/` | The API client and error envelope, queries and their keys, the change log stream, the session, idempotency keys |
| `web/src/domain/` | Pure helpers reading API data (status, formats, lease spans, descriptions, the Atelier's phases and levels, the workspace map, navigation preferences), each with tests |
| `web/src/gen/` | Generated from Rust; never edited |
| `crates/server/magentos-api/src/console.rs` | Serves `web/dist` with the `console` feature |

## Discussions

The **Discussions** screen (`/chat`, for whoever has
`io.magentos.attempt.watch`) reads the
same attempt streams as a chat: one conversation per agent that holds a
lease, with its output in blocks, the messages you sent at the moment you
sent them (queued, delivered, or not delivered), and the box that sends one.
Agents with no attempt are listed asleep. Each agent has a character whose
pose follows its phase (`web/src/components/agent/AgentCharacter.tsx`), the
same on the Atelier, the board, Reviews, and Capacity. No new endpoint: it is `GET /v1/attempts/stream`,
`GET /v1/tasks/{id}/output/stream`, and `GET`/`POST /v1/tasks/{id}/messages`.

A harness that prints Claude Code's `stream-json` reads as a chat: what the
model says are its replies, and its tool calls are folded between them as
steps (`features/chat/thread.ts`). Plain output is folded the same way, line
by line. When the model asks a question and its runner waits for the answer
(see [Questions](RUNNER.md#questions)), the agent shows **Waiting for your
reply**, counts in the sidebar's badge, and the box asks for your answer.

An agent with no task gets a box that asks it for one, for whoever may create
tasks (`io.magentos.task.create`): what you write becomes a task assigned to
that agent (`assigned_agent_id`), on its repository's head, so only it takes
it, at once. **Also open an issue** first opens one in the repository's
tracker (`POST /v1/connections/{id}/issues`) and links the task to it. Both
calls go under keys of one intent, so **Try again** after a failure never
opens a second issue (`domain/ask.ts`, `features/chat/AskBox.tsx`).

## Duties, flows, and limits

Project settings has a tab, "Duties, flows, and limits", that edits the
versioned documents of the scope in the picker (`docs/DOCUMENTS.md`): the duty
matrix, flows by name, the limits, and the blueprint catalog. A document is
edited as JSON; each save is a revision, "Approve" lets consumers use it, the
history lists revisions with a diff against the one before and a rollback, and
a save over a newer revision is refused. The page only asks: the rules (a scope
can only narrow, a locked document cannot be changed below, the hard floor)
are the server's. Changing a document needs `io.magentos.document.manage`.


## Decisions on a task

The task page shows what waits for a person, above the description
(`features/tasks/DecisionCards.tsx`). A **Flow** card names the task's flow
run, its step and status, and when the run waits at a step that asks for
approval it offers "Approve step" (`POST /v1/tasks/{id}/flow/approve`). A
**Proposed split** card lists the subtasks an agent proposed under limits in
`propose` mode and offers "Create the subtasks" or "Reject"
(`POST /v1/tasks/{id}/split-proposals/{id}/answer`); nothing is created until
a person accepts. Both buttons need `io.magentos.task.create`; without it the
card says who answers. Each answer is one intent under one key, made when the
card is shown and renewed after it succeeds.

## My preferences

The account page shows a **My preferences** card to a signed-in person
(`features/account/PreferencesCard.tsx`): the flow a new task starts with and
three switches for what to be told about. It reads and saves
`/v1/me/preferences`, which is the person's own user layer: it grants and
limits nothing, needs no capability and no approval, and a save over a newer
revision is refused.

## New task with a flow

The New task panel has a **Flow** field when the project has approved flow
documents or the person set a default flow in their preferences. The default
is preselected; "No flow" makes a plain task. Creating the task then starts the
flow on it (`POST /v1/tasks/{id}/flow`), each call under its own key derived
from the intent's, so a retry replays what already landed.

## Editing a flow as a form

On the governance page's Flows tab, a person who may manage documents edits a
flow as a form (`features/governance/FlowForm.tsx`): its description and its
steps, each with an id, the duty that does it, the kind of task it makes, a
gate (starts at once, or a person approves), and what a failure does (stop,
try again 2 to 5 times, or go back to an earlier step). Steps can be added,
removed, and moved. The form and the JSON are one text, so "Edit as JSON"
shows exactly what will be saved, and a document the form cannot show stays in
the JSON editor. The server still checks the flow against the duty matrix.

Not in the console yet: creating tasks from a feature brief.
