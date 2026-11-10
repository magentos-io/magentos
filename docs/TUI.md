# Operator console

`magentos tui` is a terminal console for the person running Magentos: what
needs them now, every task with its lease, and one task's changes and history,
kept live from the change log.

It is behind the `tui` cargo feature, so agent hosts and scripts build the CLI
without a terminal UI. Released binaries include it.

```bash
export MAGENTOS_API_URL=http://localhost:8080
export MAGENTOS_TOKEN="<MAGENTOS_OPERATOR_TOKEN from .env>"
cargo run --package magentos-cli --features tui -- tui
```

The console needs the operator token. It checks it with `GET /v1/me` before it
takes over the terminal, so a wrong URL or an agent token fails with an error
(`NotOperator`, `API_UNREACHABLE`) and leaves the terminal as it was.
`magentos users use <id>` labels its actions with a user, as for every other
command. `NO_COLOR` turns colors off.

## Screens

- **Home** shows *Needs you* beside *Tasks*, or above it in a terminal narrower
  than 120 columns. *Needs you* lists, most urgent first, tasks `claimed` or
  `running` whose lease expired (stuck until claimed again or released),
  `failed` and `blocked` tasks, and changes still `proposed`, `validating`, or
  `validated`. *Tasks* lists every task with its state, holder, and lease
  countdown, oldest first. In a wide pane, a *Model* column shows the harness
  and model each holder declared when it claimed the task, once any holder
  declared one. The list loads 200 tasks at a time: moving onto the last
  loaded task loads the next 200, up to 2,000.
- **Task** shows the task, its repository, base, lease, tracker link, and
  tags, then its changes and its change-log history (`tab` switches). History
  rows show short values as `status claimed→ready`. The lease line and each
  change show the harness and model the agent declared at the claim, not what
  the agent runs on today (see [Agent profile](API.md#agent-profile)).
- **Change** (`⏎` on a change) shows its branch, base and result commits, who
  proposed it under which epoch, a compare link for GitHub repositories, and
  the history of its own row.
- **Help** (`?`) lists the keys and every operation, marking the ones the
  token may not call, with the server version.

Lists reload as the change log reports commits, so the selection follows its
task rather than its row: a task created above it does not move it to another
task, and when the selected task leaves a list, its neighbour is selected.

The header shows whether live updates are flowing (`● live`), how many items
need you, how many operations are in flight, and the API URL.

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

| Key | Action |
|---|---|
| `j` `k` `↓` `↑`, `g` `G` | Move; first and last row |
| `tab` | Next pane, or the other tab of a task |
| `⏎` | Open the selected task, or on a task's changes, the selected change |
| `esc`, `h` | Back |
| `y` | Copy the selected task's ID, or the change's on a change screen |
| `Y` | Copy the selected task's base commit, or the change's result commit |
| `r` | Release the selected task's lease |
| `d` | Delete the selected task |
| `t`, `T` | Set a tag (`key` or `key=value`), remove a tag |
| `/` | Filter tasks |
| `:` | Command: `task <id prefix>`, `filter <text>`, `tag <k=v>`, `untag <k>`, `release`, `delete`, `refresh`, `retry`, `reconnect`, `help`, `quit` |
| `R` | Retry the last failed operation |
| `ctrl-l` | Read everything on screen again |
| `ctrl-r` | Follow live updates again after they stopped |
| `?` | Help |
| `q`, `ctrl-c` | Quit |

## Acting safely

- **Every operation asks first.** Release asks for `y`; delete asks you to type
  `delete`. The prompt names the task, the lease epoch, and the idempotency key
  the request will carry.
- **Release is fenced.** The console sends the epoch it showed you. If an agent
  claimed the task since, the API answers `STALE_LEASE` and nothing is
  released (see [operator release](API.md#task-leases)).
- **Retry is safe.** An operation that failed or whose outcome is unknown keeps
  its key, and `R` sends it again under the same key: the API replays the first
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
touched: a task, its lease, changes, tags, or tracker link. When the stream
reconnects, or a commit cannot be decoded, everything on screen is read again.
If the stream stops for good, the header says so and `ctrl-r` follows it again.

## Code layout

`crates/magentos-tui` has three layers:

- `core`: state, queries, the cache, the *needs you* rules, and
  `App::update(Msg) -> Vec<Effect>`. It does no I/O and has no terminal types,
  so another front end can reuse it and tests drive it directly.
- `ui`: drawing with ratatui and the key map. Rendering is tested against
  ratatui's `TestBackend`.
- `runtime`: the terminal, the event loop, and the effects (API calls and the
  stream), on tokio.

Operations come from `magentos-ops`, the catalog the CLI also runs, so a
release from the console and from `magentos tasks release` send the same
request.
