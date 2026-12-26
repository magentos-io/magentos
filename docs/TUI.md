# Operator console

`magentos tui` is a terminal console for the person running Magentos: what
needs them now, every task with its lease, and one task's changes and history,
kept live from the change log.

It is behind the `tui` cargo feature, so agent hosts and scripts build the CLI
without a terminal UI. Released binaries include it, as does the `tui` build of
the [downloader](LOCAL_DEVELOPMENT.md#download-the-cli).

```bash
export MAGENTOS_API_URL=http://localhost:8080
export MAGENTOS_TOKEN="<MAGENTOS_OPERATOR_TOKEN from .env>"
cargo run --package magentos-cli --features tui -- tui
```

The console needs the operator token. It checks it with `GET /v1/me` before it
takes over the terminal, so a wrong URL or an agent token fails with an error
(`NotOperator`, `API_UNREACHABLE`) and leaves the terminal as it was.
`NO_COLOR` turns colors off.

## Screens

A tab bar under the header switches between eight views, `1` to `8`:

- **Home** shows *Needs you* above *Tasks*, beside *Agents*; the panes stack in
  a terminal narrower than 120 columns. `tab` moves between them.
  - *Needs you* lists, most urgent first: tasks `claimed` or `running` whose
    lease expired (*stuck* until claimed again or released); leases whose
    holder let the time to renew pass (*silent*: the lease still holds and
    lapses on its own); changes `validated` and waiting for approval; `failed`
    and `blocked` tasks; and changes still `proposed` or `validating`. Each
    row says why on a second line and offers the keys that settle it.
  - *Tasks* lists every task with its state, agent, lease countdown, attempts
    used (`TRY 1/3`), and where its open change stands, oldest first, with a
    count per state at the bottom. The list loads 200 tasks at a time: moving
    onto the last loaded task loads the next 200, up to 2,000.
  - *Agents* lists the agents of the projects in scope, what each runs on, the
    task it holds, and what it does: working (renewing in time), silent, lease
    lapsed, waiting on checks or on your approval, idle, or disabled.
- **Tasks** shows the task list alone, wide enough for a *Model* column with
  the harness and model each holder declared when it claimed the task.
- **Changes** lists the open changes in scope; `⏎` opens one.
- **Agents** shows the agent list alone.
- **Log** shows the latest 200 change log entries, newest first; `⏎` opens
  the task an entry belongs to.
- **Report** shows how often you stepped in over the last 14 days against the
  changes merged: a bar per day for each, the totals, interventions per
  change merged, and the operations you ran most. Below, the deliveries the
  worker gave up on, with their last error; `e` sends the selected one back
  to the worker, and `⏎` opens the change it was about. See
  [Stepping in](API.md#stepping-in).
- **Queues** shows each repository in scope with its policy (`into main · 1
  approval · merge`) and its open changes by stage: *opening* (the worker has
  yet to open the pull request), *checks*, *your approval*, and *merging*,
  with how many checks passed or approvals were given. `⏎` opens a change;
  `a` and `x` give a verdict from the list.
- **Graph** shows which tasks wait on which: each task under the depth of its
  longest chain of prerequisites, what it still waits on (`◷ Add the schema`,
  or `✓` once they completed), and how many tasks wait on it. `:depend <id
  prefix>` makes the selected task wait on another and `:undepend <id prefix>`
  stops it; an agent cannot claim a task while it waits. See
  [Task dependencies](API.md#task-dependencies).
- **Catalog** shows the whole catalog as a tree, whatever the scope: each
  organisation with its groups, connections, and projects; each project with
  its repositories (`main · 1 approval · merge · via github-acme`), how many
  agents it has, and its own connections; then each user with what they own.
  It has its own keys: `n` creates under the selected row (`project shop`,
  `group web`, `repository web https://… main`, or a top-level `organization`
  or `user`), `r` renames, `e` edits a project's lease cap or a repository's
  remote, branch, approvals, and merge method (`key=value`, prefilled), `m`
  moves a group, project, or repository (by name or ID prefix), `X` deletes,
  and `⏎` narrows the console to the project or repository and shows its
  tasks. A move shows what it would detach and a delete what it would take
  before you confirm; see
  [Organising the catalog](API.md#organising-the-catalog). `c` and `C`
  connect GitHub for the selected row's owner (see *Connections*).
- **Analytics** (`A`) shows first what is going on now, pushed by the
  analytics service's live stream: attempts running and waiting, busy
  slots, the last 15 minutes' claims, endings, and cost, rules firing, and
  the running attempts with their phase, how long they have run, their
  tokens and cost, and `silent` when their lease went unrenewed; then the
  last 7 days in scope, newest first, from
  the analytics service (docs/ANALYTICS.md): attempts ended, the share that
  succeeded, their median duration, and the model cost, with how far
  analytics lags the events; then each alert rule, firing or not, with the
  value it last read. It reads again when tasks change and on `ctrl-l`. Without
  an analytics service, it says so; the other views work as before.
- **Documents** (`O`) lists the duty matrices, flows, limits, blueprints,
  feature briefs, and preferences that one scope holds: the repository or
  project in scope, else the whole deployment (see *Scope and filters*). Each
  row shows the kind, name, revision, status (`draft` or `approved`), and
  `locked` when the scopes below may only narrow it; beside the selected one
  are its hash, age, and content. With a repository in scope, a panel above
  the list shows the limits in force there (the revision of the narrowest
  limits document, or *built-in*). It is read-only for now: save, approve, and
  roll back through `magentos documents` or the web console.
- **Connections** (`0`) lists every connection by name with its provider,
  owner, and status (`reconnect_required` and `revoked` stand out), and beside
  the selected one its auth method, age, ID, settings, and the repositories
  that read through it. `r` renames and `X` deletes it, as in the catalog, and
  `y` copies its ID. `c` connects GitHub by device code and `C` in the browser;
  both ask for the connection's name (`github` offered), then optionally
  `in <owner>` such as `in org acme` or `in project shop`. Without one it goes
  to the selected connection's owner, or the selected catalog row's (a group
  belongs to its organisation, a repository to its project), or the project in
  scope.
  - **By code** works anywhere, over SSH too: the console shows a short code,
    copies it, and opens `github.com/login/device`, where you type it on any
    device. It asks the API every few seconds until you agree, never sooner
    than GitHub allows, and shows how long the code has left.
  - **In the browser** needs the console and the browser on one machine: it
    listens on `127.0.0.1:50209`, as `magentos connections oauth` does, opens
    GitHub's consent page, and has the API exchange the code once GitHub
    redirects back. It gives up after five minutes.

  In the dialog, `o` opens the page again, `y` copies the code or the page,
  `esc` stops (and frees the port), and after a failure `r` starts again. The
  new connection is selected once it is listed. Neither flow shows a token: the
  API exchanges and stores it encrypted. Connecting needs the
  `io.magentos.catalog.manage` capability. A personal access token is still
  added with `magentos connections create`.

Deeper screens replace the tab bar with where they are, such as
`Home › e21b04d9  Reject stale epoch  [claimed]`:

- **Lease** (`⏎` on a *stuck* or *silent* item, or on an agent holding a
  task) answers "release, or wait?": the lease from its claim to its lapse,
  each renewal on one line, the holder's renewal rhythm, the agent with its
  token, what the task produced so far, and the task's timeline.
- **Task** shows the task with its priority, the first line of its
  description (*asks*), its repository, base, lease, *placement* (what it
  requires, and the agent the [planner](PLACEMENT.md) reserved it for, with
  the cost and the time left), tracker link, and tags,
  then its changes, its change-log history, and its flow (`tab` switches). The
  *Flow* tab shows the run's flow, step, try, status, and the revision it
  pinned; when it waits for a person, `a` approves the next step after a
  confirmation (the same key approves a change on the change screen). Each change
  says in *Why* why it stopped: the rejection note, the failed checks, or the
  worker's outcome. History
  rows show short values as `status claimed→ready` and agents by name. The
  lease line and each change show the harness and model the agent declared
  at the claim, not what the agent runs on today (see
  [Agent profile](API.md#agent-profile)).
- **Change** (`⏎` on a change) is where you review it. The top shows its
  commits, who proposed it under which epoch, its pull request, the
  repository's policy (`0 of 1 approvals · checks must pass · merges by merge
  at the result`), and how it ended, if it did. Below, the diff the Git host
  computes between the base and the result, the checks observed on the result
  (`✓` passed, `✗` failed, `◷` running) with the verdicts given, and the
  history of the change. `]` `[` jump between files, `}` `{` between hunks, and
  `j` `k` scroll; `d` gives the diff the whole screen; `tab` moves to the
  history. `c` copies `git fetch` and `git checkout` commands to try the
  result locally. See [Integrating a change](API.md#integrating-a-change).
- **Import** (`i`) lists the open issues of the tracker behind the repository
  in scope, newest first, under the commit a task made of one starts from
  (`main @ c0ffee12 of acme/app`). `⏎` makes a task of the selected issue,
  titled like it and linked to it; the screen stays open for the next one. An
  issue that already has a task is refused.
- **Help** (`?`) lists the keys and every operation, marking the ones the
  token may not call, with the server version.

Lists reload as the change log reports commits, so the selection follows its
task rather than its row: a task created above it does not move it to another
task, and when the selected task leaves a list, its neighbour is selected.

The header shows whether live updates are flowing (`● live`), how many items
need you, your interventions over the last seven days as a bar per day with
the fortnight's interventions per merged change (`◆ ·▃█ 0.75/merge`), how many
operations are in flight, and the API URL.

With more than one repository in scope, the task list in a wide enough
terminal names each task's repository.

A new task (`n`) or an import (`i`) goes to the repository in scope, or to the
only repository of the project in scope; otherwise narrow it with `:repo`
first. Both start the task from where the repository's default branch points
when you ask (see [Where a repository stands](API.md#where-a-repository-stands)).

## Scope and filters

The console shows every project until you narrow it from the command line
(`:`):

- `:project acme` shows one project, and `:repo web` one repository, by name
  or ID prefix. The header names the scope.
- `:repo` with no name widens back to the repository's project, and `:all` or
  `:project` with no name shows everything again.

The scope applies to every list: *Needs you*, *Tasks*, and the open changes.

`/` filters the task list. A filter mixes words and two narrowing terms:

```text
status:failed tag:team=payments login
```

`status:` and `tag:` are sent to the API, so they narrow every page, not only
the loaded ones. Words match the loaded tasks by title, state, or ID prefix.
An unknown state or a malformed tag is refused and the filter stays as it was.
*Needs you* ignores the filter: a stuck lease shows there whatever the list is
narrowed to.

## Keys

The key bar at the bottom shows the keys that matter on each screen; `◆`
marks the operations that count as an *intervention*, an operator stepping in
where the agents and the worker should have got on alone.

| Key | Action |
|---|---|
| `1` … `9`, `0`, `A`, `O` | Home, Tasks, Changes, Agents, Log, Report, Queues, Graph, Catalog, Connections, Analytics, Documents |
| `j` `k` `↓` `↑`, `g` `G` | Move; first and last row |
| `tab` | Next pane, or the other tab of a task |
| `⏎` | Open the selected item |
| `esc`, `h` | Back |
| `y` | Copy the selected task's ID, or the change's on a change screen |
| `Y` | Copy the selected task's base commit, or the change's result commit |
| `R` | Release the selected task's lease ◆ |
| `w` | Wait for a silent lease to lapse instead of releasing it |
| `D` | Disable the selected agent, or the holder of the selected lease |
| `L` | The task's whole history, from the lease screen |
| `X` | Delete the selected task |
| `n` | New task: asks for a title, then shows the commit it starts from |
| `i` | Make tasks of the open issues of the repository's tracker |
| `e` | Requeue the selected `failed` or `blocked` task with one more attempt ◆, or retry the selected dead letter |
| `a`, `x` | Approve ◆ or reject ◆ the selected or shown change, with a note |
| `]` `[`, `}` `{` | Next or previous file, next or previous hunk of the diff |
| `d` | Give the diff the whole screen, or give the rest back |
| `c` | Copy the commands that check the change's result out |
| `t`, `T` | Set a tag (`key` or `key=value`), remove a tag |
| `/` | Filter tasks |
| `:` | Command: `home`, `tasks`, `changes`, `agents`, `log`, `report`, `queues`, `graph`, `catalog`, `connections`, `connect [<name> [in <owner>]]`, `connect-browser [<name> [in <owner>]]`, `task <id prefix>`, `filter <text>`, `tag <k=v>`, `untag <k>`, `depend <id prefix>`, `undepend <id prefix>`, `new`, `import`, `release`, `wait`, `disable`, `approve`, `reject`, `requeue`, `delete`, `refresh`, `retry`, `reconnect`, `grant user|agent <id> <capability> [ttl]`, `revoke <grant id>`, `answer <request id> approve|deny`, `delegation on|off`, `help`, `quit`; `tab` completes a command, or a project or repository name after `project` or `repo`, and lists the candidates when several fit |
| `r` | Retry the last failed operation |
| `ctrl-l` | Read everything on screen again |
| `ctrl-r` | Follow live updates again after they stopped |
| `?` | Help |
| `q`, `ctrl-c` | Quit |

In the catalog, `n`, `r`, `e`, `m`, `X`, `⏎`, `c`, and `C` act on the
selected row instead (see *Catalog* above), and among the connections `c`,
`C`, `r`, and `X` do (see *Connections*); every other key works as everywhere
else.

## Acting safely

- **Every operation asks first.** Release, requeue, creating a task, and
  retrying a dead letter ask for `y`; delete asks you to type `delete`, and
  disabling an agent `disable`. The prompt names the task, the lease epoch,
  what the operation changes, the `magentos` command that makes the same
  request, and the idempotency key the request will carry.
- **A verdict takes a note, then a `y`.** `a` and `x` first ask for an
  optional note, kept with the verdict, then show what follows: how many
  approvals the policy still needs and whether the worker merges at once, or
  whether the task goes back to `ready` or to `failed`. Typing a note never
  confirms. An approval merges only the result commit you reviewed: a branch
  that moved is not merged.
- **Waiting is free.** A silent agent's lease lapses on its own; `w`, on the
  item or in the release prompt, takes it off *Needs you* until then. If it
  lapses with nobody claiming the task, it comes back as *stuck*.
- **Release is fenced.** The console sends the epoch it showed you. If an agent
  claimed the task since, the API answers `STALE_LEASE` and nothing is
  released (see [operator release](API.md#task-leases)).
- **A move or delete shows what it takes.** Moving a project or repository
  reads the API's preview first: what blocks the move, which it refuses to
  confirm, and what it would detach, which `y` then detaches. Deleting a
  catalog row lists what it owns, and goes with `--force` only when it owns
  something. Until the preview is read, nothing can be confirmed.
- **Retry is safe.** An operation that failed or whose outcome is unknown keeps
  its key, and `r` sends it again under the same key: the API replays the first
  outcome instead of acting twice. The key is also sent as `X-Request-Id`, so
  `magentos logs list --request-id <key>` shows what it changed.
- **Only offered operations show.** The console reads the token's capabilities
  from `GET /v1/me` and refuses, without calling the API, an operation the
  token may not call.

## Copying

`y` and `Y` set the clipboard with the OSC 52 escape sequence, so they work
over SSH and inside tmux (with `set -g set-clipboard on`). A terminal that does
not support OSC 52 ignores it; the status line still shows what was copied.

## Live updates

The console follows `GET /v1/logs/stream` and reads again only what a commit
touched: a task, its lease, changes, tags, or tracker link, or a change's
pull request, checks, or verdicts. The report and the dead letters are read
again after any commit. A change's diff is read once: its base and
result never move. When the stream
reconnects, or a commit cannot be decoded, everything on screen is read again.
If the stream stops for good, the header says so and `ctrl-r` follows it again.

## Code layout

`crates/front-ends/magentos-tui` has three layers:

- `core`: state, queries, the cache, the *needs you* rules, and
  `App::update(Msg) -> Vec<Effect>`. It does no I/O and has no terminal types,
  so another front end can reuse it and tests drive it directly.
- `ui`: drawing with ratatui and the key map. Rendering is tested against
  ratatui's `TestBackend`.
- `runtime`: the terminal, the event loop, and the effects (API calls, the
  stream, opening the browser, and the OAuth redirect listener), on tokio.

Connecting is not an operation of `magentos-ops`: starting and polling a
device authorization change nothing to replay, and completing the browser flow
takes no key because its state is single use. `core::connect` holds the
dialog's state and decides when to poll, on the clock; the browser opener and
the redirect listener come from `magentos_client::oauth`, shared with the CLI.

Operations come from `magentos-ops`, the catalog the CLI also runs, so a
release from the console and from `magentos tasks release` send the same
request.

## Runners and attempts

`F` shows what every agent's runner is doing now: task, phase, whether it is
draining, tokens, and when it last printed. `⏎` opens the attempt of the
selected agent: its output as it is written (`j`/`k` scroll), and the messages
sent to it with their state. `m` sends a message, `p` drains the selected
agent, `u` resumes it, and `R` releases the lease, which stops the attempt.
The commands `send`, `drain`, and `resume` do the same.

