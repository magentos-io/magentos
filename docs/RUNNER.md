# Agent runner

`magentos run` starts coding-agent harnesses (Claude Code, Codex, opencode, or
any command) on the tasks of its agents' projects and keeps the Magentos
protocol for them. It needs no checkout: it clones each task's repository
through the [Git proxy](GIT_PROXY.md) when it first needs it. The model only reads, codes, tests, and commits. The runner claims the
task, renews the lease while the session shows activity, runs the local checks,
pushes the branch, and proposes the change, or gives the task back when the
harness dies, idles, or runs out of time.

It is behind the `runner` cargo feature of `magentos-cli`. Released binaries
include it, as does the `tui` build of the
[downloader](LOCAL_DEVELOPMENT.md#download-the-cli).

```bash
magentos init --github acme/app
magentos agents enroll claude --count 3 --harness claude-code --model claude-sonnet-5-5
magentos run --check
magentos run --agents 3
```

The manual mode, where a harness drives the [MCP tools](MCP.md) itself, stays
available: `magentos agents enroll <name>` without `--count` writes `.env` and
`.mcp.json` as before.

## Sessions

`enroll --count 3` enrols `claude-1` to `claude-3` and writes one credentials
file per agent to the git-ignored `.magentos/agents/<name>.env` (mode 0600).
`magentos run` starts one session per agent file, all of them by default,
`--agents N` for the first N, or `--agent NAME` (repeatable) for named ones.
The global `--token` and `MAGENTOS_TOKEN` are not used: each session calls the
API with its own agent's token, re-read before every claim, so enrolling an
agent again renews its token without restarting the runner.

Each session loops:

1. **Claim** with `POST /v1/tasks/next`, for any repository of the agent's
   project, or the one `--repository` names. It asks only for repositories the
   proxy can serve (`proxied_repositories_only`), so a task it cannot clone
   never spends an attempt. With no task ready, wait `poll_interval` (30 s,
   give or take a fifth) and ask again.
2. **Prepare**: clone the task's repository into the [cache](#repositories),
   or fetch what is new, read its [`.magentos.toml`](#configuration), and add
   a worktree on the branch `magentos/<task>-e<epoch>` at the task's
   `base_sha`. The branch name carries the lease epoch, so a session that
   lost its lease can never write the branch of the next one.
3. **Work**: start the harness in the worktree with the rendered prompt.
4. **Check**: when it exits with success, run the `[[checks]]` in order. When
   one fails and `fix_rounds` allows, start the harness again with the failure
   in the prompt.
5. **Publish**: commit what the model left uncommitted (`commit_leftovers`; the
   repository's commit hooks do not run on that commit unless `commit_hooks`
   is true, because they depend on tools and paths of the host, such as a
   `pre-commit` in a virtualenv: put what must hold in `[[checks]]`),
   push the branch, and propose it with `POST /v1/tasks/{id}/changes`.
6. **Release** instead when the harness exits with an error or a signal, the
   checks still fail, the model committed nothing, the session idles, or the
   task takes longer than `max_duration`. Work already committed is pushed to
   the lease branch first, so it is not lost.
7. **Clean up**: remove the worktree (see `keep_worktree`), and its local branch
   once every commit on it was pushed. The remote branch is kept.

A session retires when its agent's token expires within `max_duration` (it
says which `enroll` command renews it), when the API refuses the token, after
`--max-tasks` tasks, when the harness died within 20 seconds twice in a row,
or when three tasks in a row could not be prepared: a missing program, a bad
configuration, or a Git proxy that is off would otherwise spend the attempts
of the whole backlog. After a task it could not prepare, a session waits
`poll_interval` before the next claim.

Sessions start two seconds apart. Before its first claim, each one pushes what
an earlier run left in its worktree and gives back the leases its agent still
holds, which only a run that was killed can leave.

Ctrl-C once stops new claims and lets the current tasks finish. Twice, or a
termination signal, stops the harnesses and gives their tasks back. Three
times exits at once; the leases then lapse on their own at `expires_at`, and
the next run cleans up the worktrees.

## Runner host

Each session registers the machine as its agent's
[runner host](API.md#runner-hosts) before its first claim, so the server
counts the machine's capacity once for all of its agents, even when they work
for different projects. The host's ID is kept in
`~/.local/state/magentos/runner/host-id` (`$XDG_STATE_HOME` when set), so
every run on the machine is the same host.

The runner reports the host name, `arch` and `os`, the `cpu` cores and
`memory` (in MiB), and the Git version. Facts given on the command line
replace or complete them:

```bash
magentos run --host-name gpu-box --hardware gpu=nvidia-l4 --capacity memory=48gib \
  --capacity gpu=1 --software rust=1.90
```

While it runs, the runner reports the host's availability every 30 seconds
with the first agent's token: what each session works on and until when at
the latest (its claim plus `max_duration`), the capacity its tasks leave, and
the repositories it has cached (at most 64). A failure earns one warning per outage.

The report carries the host's load, `cpu_percent` (one-minute load average over
the CPUs) and, on Linux, `memory_percent`, for display only. The runner reads
its agent file again before each report, so a new token is used at once.

The host also sends its `[runner.offer]`: the repositories, priorities, and
waits it accepts. The planner never reserves a task for the host outside it
(see [PLACEMENT.md](PLACEMENT.md)); `repositories` also limits what its
sessions claim.

`--no-host` registers and reports nothing. A server that refuses the registration, or an
older one without runner hosts, only earns a warning: the sessions work as
before.

## Repositories

The runner keeps a bare clone of every repository it has worked on in
`~/.cache/magentos/runner/<id>.git` (`$XDG_CACHE_HOME` when set; `--cache-dir`
names another directory for all of them). The first task of a repository
clones it; later ones fetch only what is new. No Git host credential is
needed: every fetch and push goes through the [Git proxy](GIT_PROXY.md) with
the token of the session's agent. A repository can therefore be run only when
the proxy is enabled and the repository has a connection and an `http` or
`https` remote.

```bash
magentos run                      # every repository of the agents' projects
magentos run --repository <id>    # one of them only
magentos run --agents-dir ~/agents/acme-app --agents 3
```

`--config <file>` (or `MAGENTOS_RUNNER_CONFIG`) names the host file exactly: a
missing file is an error, while the default `.magentos/runner.toml` may be
absent. `magentos run` needs no checkout; `--check` prints the cache directory
it resolved.

The agents' credentials files come from `--agents-dir`, `.magentos/agents` of
`--dir` by default; `magentos agents enroll` writes them.

When it starts, the runner deletes the clones no task has used for
`cache_retention` (30 days; `"never"` keeps them all). A clone is kept
whatever its age if deleting it would lose work, that is when a worktree has
uncommitted changes or a commit is on no branch of the repository, and also
when no agent can fetch it to check. Files Git ignores, such as build outputs,
do not keep a clone.

Commits by the runner and the harness use the machine's Git identity
(`GIT_AUTHOR_*`, `GIT_COMMITTER_*`, or the Git configuration). Where it says
nothing, they are by the agent, as `<name>
<<agent id>@agents.magentos.invalid>`. The identity reaches task containers
too.

## Leases

The runner asks for the project's lease length (`max_lease_seconds`, 300 s by
default; raise it with `magentos projects update --max-lease-seconds` for slow
local models) and renews at `renew_before`, about two thirds of the way. It
renews only while the session is active: every `heartbeat` (15 s) it looks for
a new commit, a change in the worktree, or new output from the harness. The
runner's own work (fetching, checks, pushing) counts as activity.

| Condition | What the runner does |
| --- | --- |
| No activity for `idle_timeout` (10 min) | stop the harness, push its commits, release |
| The task ran for `max_duration` (60 min) | stop the harness, push its commits, release |
| The harness exited with an error or a signal | release at once |
| Renewal answered `STALE_LEASE` or `CONFLICT` | stop the harness, push its commits; no release, no proposal |
| Renewal failed with a retryable error | retry with the same key until 10 s before `expires_at`, then as above |
| The runner was killed | the lease lapses at `expires_at`; the task can be claimed again |

Output alone can come from a model looping on itself, which is why
`max_duration` caps every task whatever the activity.

Stopping a harness sends `SIGTERM` to its whole process group, then `SIGKILL`
after 10 seconds, so the tools it started stop with it. On Windows,
`taskkill /T /F` ends the process tree.

## Idempotency keys

Every mutation but the claim uses a key derived from what it acts on, so a
retry, even from a restarted runner, replays the first outcome:

| Call | Key |
| --- | --- |
| `POST /v1/tasks/next` | `runner-next-<uuid>`, new per claim, reused for its retries |
| `POST /v1/tasks/{id}/renew` | `runner-renew:<task>:<epoch>:<renewal number>` |
| `POST /v1/tasks/{id}/release` | `runner-release:<task>:<epoch>` |
| `POST /v1/tasks/{id}/changes` | `runner-propose:<task>:<epoch>:<result_sha>` |

When a proposal's outcome stays unknown after its retries, the runner looks
for the change with `GET /v1/changes?task_id=` instead of proposing again under
a new key.

## Configuration

Two files, because one runner serves many repositories:

| File | Read from | Decides |
| --- | --- | --- |
| The host's, `.magentos/runner.toml` of `--dir` (`--config` names another) | this machine, at start | `[runner]`, `[harness.<name>]`, `[lease]` |
| A repository's, `.magentos.toml` | its default branch, at each task | `[[checks]]`, `[prompt]`, `[lease]` |

A repository is never read from a task branch, so a model cannot change the
checks it is judged by, and it decides nothing about how the machine runs
([why](adr/0006-repositories-do-not-configure-the-host.md)): `[runner]` and
`[harness]` in its file are ignored with a warning, as are `[[checks]]` and
`[prompt]` in the host's. A repository's `[lease]` replaces the host's, but
never raises `max_duration` above it.

Every section is optional: without any file, a session runs the preset its
agent's `harness` profile names, with no checks and the built-in prompt.
Unknown keys are refused. Durations take seconds (`30`) or a unit (`30s`,
`10m`, `1h`).

The host's `.magentos/runner.toml`:

```toml
version = 1

[runner]
agents = 3                          # default of --agents
worktree_dir = ".magentos/worktrees" # in each repository's cache
poll_interval = "30s"
max_parallel_checks = 1             # sessions running their checks at once
keep_worktree = "on-failure"        # never | on-failure | always
# cache_dir = "/var/cache/magentos"  # --cache-dir wins; $TMPDIR/magentos/runner with docker
cache_retention = "30d"             # delete clones unused this long, or "never"
commit_leftovers = true             # commit what the model left before pushing
commit_hooks = false                # run the repository's commit hooks on those commits
telemetry = true                    # report phases, checks, and tokens to analytics
live_output = true                  # send redacted output so people can watch

[runner.executor]
kind = "host"                       # host | docker
# image = "ghcr.io/acme/dev:1"      # the default image; optional when kits or `images` give one
# images = { "io.magentos.lang.rust" = "ghcr.io/acme/dev-rust:1" }  # by detected pack
# pass_env = ["CLAUDE_CODE_OAUTH_TOKEN"]  # host variables copied into the container
# network = "none"                  # Docker's default network when absent
# mounts = ["/opt/cache:/opt/cache:ro"]
stop_timeout = "10s"

[runner.offer]                      # what the host accepts; see PLACEMENT.md
# repositories = ["<repository id>"]
# min_priority = 10
# warm_only = true
# max_wait_seconds = 120

[lease]
heartbeat = "15s"
idle_timeout = "10m"
max_duration = "60m"
reply_wait = "5m"                   # how long a question waits for a reply; "0s" never asks

# Adds a harness, or replaces a preset of the same name. The key is the
# agent's `harness` profile.
[harness.claude-code]
command = ["claude", "-p", "{prompt}", "--output-format", "stream-json", "--verbose",
           "--permission-mode", "acceptEdits", "--strict-mcp-config"]
model_args = ["--model", "{model}"]       # added when the agent declares a model
allow_args = ["--allowedTools", "Bash({command}:*)"]  # once per allowed command
skills_dir = ".claude/skills"             # where the harness reads skills; absent: none delivered
prompt_via = "arg"                        # arg | stdin | file
input = "next-round"                      # next-round | stream-json, see Messages
env = { }
```

A repository's `.magentos.toml`:

```toml
version = 1

[[checks]]
name = "fmt"
run = "cargo fmt --check"                 # a string runs in the shell
timeout = "5m"

[[checks]]
name = "check"
run = ["cargo", "xtask", "check", "--no-test"]  # an array runs as is
timeout = "20m"
env = { CARGO_TARGET_DIR = "target/runner" }

[prompt]
template_file = ".magentos/prompt.md"     # in the repository; or template = """..."""
fix_rounds = 1
```

### Upgrading from a working copy

Earlier runners worked in a checkout and read one `.magentos.toml` there.

- Move `[runner]` and `[harness]` to `.magentos/runner.toml` on each runner
  machine. Checks and the prompt stay in the repository.
- `runner.remote` and `runner.git` are ignored: connect each repository and
  enable the Git proxy.
- `magentos run` now claims tasks of every repository of the project; pass
  `--repository` to keep to one.
- Records and logs moved from `.magentos/runs` to the state directory. Let
  tasks finish before upgrading: the new runner does not clean up what an old
  one left in a checkout.

Placeholders of a harness command: `{prompt}`, `{prompt_file}`, `{model}`,
`{worktree}`, `{task_id}`, and `{branch}`. With `prompt_via = "stdin"` the
prompt is written to the harness's standard input; with `file`, pass
`{prompt_file}` yourself.

`read_only_args` replaces `allow_args` when the runner talks in a discussion,
which only reads: the `claude-code` preset passes `--tools Read,Grep,Glob`, so
the model has no shell and no editor. A discussion also gets none of the
task's secrets. `codex` and `opencode` have no `read_only_args` yet, so the
runner refuses their discussions (it releases the task with a message that
says why) rather than trust the prompt alone: set `read_only_args` in a
`[harness.<name>]` if their CLI has a read-only switch.

`allow_args` is for harnesses that ask permission per command: it is repeated
for `git add`, `git commit`, `git status`, `git diff`, `git log`, `git ls-files`,
`git show`, and each
check's command line, so the model can test and commit. It never allows
`git push`.

Presets, used when no `[harness.<name>]` has the agent's harness name:

| Name | Command |
| --- | --- |
| `claude-code`, `claude` | `claude -p --input-format stream-json --output-format stream-json --verbose --permission-mode acceptEdits --strict-mcp-config --disallowedTools PowerShell`, with `--model` and `--allowedTools`; the prompt and [messages](#messages) go to its standard input |
| `codex`, `codex-cli` | `codex exec --sandbox workspace-write {prompt}`, with `--model` |
| `opencode` | `opencode run {prompt}`, with `--model` |

### Prompt template

`{{name}}` inserts a variable; an unknown one is refused when the
configuration is read. The built-in template is
[`default_prompt.md`](../crates/front-ends/magentos-runner/src/default_prompt.md).

| Variable | Value |
| --- | --- |
| `task.id`, `task.title`, `task.description`, `task.priority`, `task.base_sha` | the task |
| `branch` | the worktree's branch |
| `repository.default_ref` | the repository's default ref |
| `external_url` | the tracker issue, if any |
| `history` | earlier attempts and how each ended, with a heading, or nothing |
| `checks` | the checks to run, with a heading, or nothing |
| `resume` | what an earlier attempt left to continue from, or nothing |
| `check_failure` | the failed check's output in a fix round, or nothing |

A template without `{{check_failure}}` gets the failure appended in fix rounds.

## No checkout needed

`magentos run` works from any directory. A task's repository is fetched on
demand, through the Git proxy, into the cache directory (the system's
temporary directory with the Docker executor). With the host executor the task
gets a worktree there. With the Docker executor nothing of the repository is
checked out on the host: the container clones it, with its objects shared, from
the cache mounted read-only, into a Docker volume (`magentos-ws-<task>`) that is
removed with the container unless `keep_worktree` keeps it. The container has
no credential: its commits leave as a bundle that the host fetches into the
cache and pushes. The kit's language detection and the choice of checks read
the commit in the cache.

A repository with no `[[checks]]` and no kit gets the checks its files suggest
(`mvn -B -ntp verify` for a `pom.xml`, `cargo test` for a `Cargo.toml`, and so
on), and the runner says so. The harness may run only the checks it is given
and Git, so without any it cannot build or test.

## Sharing work between sessions

Sessions of one runner share a courier: the kit profile of a repository is
reused for a minute and fetched once when several tasks ask at the same time,
and a Docker image is pulled once and only when the host lacks it. A profile is
policy, so it is never served when it is stale. Tools keep their own
checksum-keyed cache; skills are leased to a task and are fetched each time.

## Docker executor

With `[runner.executor] kind = "docker"`, each task runs in a container of
`image`, started when its secrets are ready and removed once the runner has
published (a host worktree is mounted from the host; see
[No checkout needed](#no-checkout-needed) for the Docker clone):

- The container mounts its workspace volume at `/magentos/work`, the cache
  (read-only), and the task's run directory (its prompt, read-only), each at
  its own path, plus `mounts`. It runs as the runner's user, on `network` when set.
  The image's entrypoint is replaced by `sleep`: the image needs `sleep`, `sh`
  for shell checks, and what the harness and the checks run, Git included.
- **The capacity the task reserves becomes the container's limits**:
  `io.magentos.task.requires.capacity.memory` becomes `--memory`, `cpu`
  becomes `--cpus`, and `gpu` becomes `--gpus` (rounded up). The reservation
  the server counted on the [runner host](#runner-host) is what the kernel
  enforces.
- **The image** is the kit's verified image when the server gave one, else the
  `images` entry of the detected pack, else `image`. `--check` verifies each.
- **A repository in several languages** matches several [packs](PACKS.md): the
  main pack's container runs the harness and its checks, and each other pack
  gets a sidecar container of its own image over the same worktree, where that
  pack's checks run (named `magentos-<task>-p1`, and so on). Each pack starts
  from its own language image, so no single image holds all toolchains. On the
  host executor every check runs on the host.
- **The harness logs in inside the container**, where the host's login is not:
  name the host variables to copy in `pass_env`, such as
  `["CLAUDE_CODE_OAUTH_TOKEN"]` (from `claude setup-token`) or
  `["ANTHROPIC_API_KEY"]`, and export them before `magentos run`. The home
  directory is `/tmp/home`.
- The harness and the checks run through `docker exec`. Their variables, the
  task's secrets among them, reach the `docker` command's environment and are
  passed by name: no value is written to a command line or a file.
- Git, the agent's token, and the API stay on the host: the runner fetches,
  pushes, and proposes outside the container.
- `magentos run --check` checks that Docker answers and that the image is on
  the host (`docker pull` it first).
- The container is stopped with `stop_timeout` (10 s) once the harness and the
  checks are done, or when the task is given back. A check that timed out
  stops its `docker exec`; what it started inside lasts until then.

The container isolates the task from the host and from the other tasks, not
from the repository: it can write the shared Git directory, as a harness on the
host can. `MAGENTOS_TEST_DOCKER_IMAGE=magentos-shell:latest cargo test -p
magentos-runner` also runs a task in a container. The executor is the host's
choice, in `.magentos/runner.toml`.

## Kits

When a scope turns [kits](KITS.md) on for a repository, the runner asks the
server for the run profile (`POST /v1/kits/profile`) after the checkout and
works under it: the kit's commands replace the repository's `[[checks]]`
(its own argv checks that the kit allows are kept; shell lines run only in
`any` mode), each command is checked against the profile before it starts, the
container is closed (no capabilities, read-only root, the profile's limits, no
network unless the agent holds `io.magentos.exec.network`), and the tools the
image lacks are installed into `<state_dir>/tools`. A repository may add a
`[kit]` table to its `.magentos.toml` (`pack`, `commands`, `exec_mode`,
`network_hosts`, `limits`); only what narrows is kept, and the rest is
reported as ignored.

`magentos kits image build` runs `docker build` for a build the server
rendered, with no Magentos credential in its environment.

## Files

```text
.magentos/agents/<name>.env           credentials of one agent (0600, git-ignored)
.magentos/runner.toml                 the host's configuration

~/.local/state/magentos/runner/       ($XDG_STATE_HOME when set)
  host-id                             the runner host's ID
  runs/<name>/current.json            the task in progress, to clean up after a crash
  runs/<name>/<task>-e<epoch>/
    task.json                         the task as claimed
    prompt.md                         the rendered prompt
    harness.log                       the harness's output
    checks.log                        the checks' output

~/.cache/magentos/runner/             ($XDG_CACHE_HOME when set)
  <repository id>.git/                the bare clone
    .magentos/worktrees/<task>-e<epoch>/  the worktree
```

## Telemetry

With `runner.telemetry = true` (the default), each session tells the
[analytics service](ANALYTICS.md#reports-from-runners) how its attempts go,
under the agent's own token:

- when each phase starts, so the attempt's phase shows while it runs, and
  how long it took and whether it succeeded: `clone` (fetching the base
  commit), `prepare` (the whole preparation, worktree included), `harness`
  (each round), `checks` (each round's checks), and `push`;
- each check run, by its name in this file;
- the model tokens the harness used, read from its log every 30 seconds
  while a round runs, then corrected by the round's final total, so the
  cost of a running attempt grows as it goes. Only Claude Code's
  `stream-json` output says, so other harnesses report no usage.

Reporting never slows or fails a task: reports wait in a queue of 512 that
drops what overflows, with a warning, and leave in batches every two
seconds. A deployment without analytics answers that it has none, and the
session stops reporting until its next task. When a task ends, the session
waits at most five seconds for its last reports to leave.

Analytics records these as `reported`, not observed, and uses them for
display and cost only: what a runner says never decides where a task goes.

## Watching attempts

While a task runs, its session tells Magentos what the attempt is doing: the
phase (`preparing`, `harness`, `checks`, `publishing`, `finished`), the
harness round, and the model tokens so far. With `runner.live_output = true`
(the default) it also sends the output of the harness and the checks and the
session's own events, through `POST /v1/tasks/{task_id}/reports`. Set it to
`false` when the repository's source must not reach the control plane: only
the activity is sent then.

Before a line leaves the host, the task's secrets, the agent's token, and
configured variables of twelve characters or more are replaced by
`[secret NAME]`. This catches a value printed as is, not an encoded or split
one, and not a credential the runner does not know about.

It never slows or fails a task: lines wait in a bounded queue that drops the
oldest and says so, and an API without the route is left alone. Magentos keeps
up to 10 MiB per attempt, in lines of at most 8 KiB, for seven days by default
(`MAGENTOS_WORKER_ATTEMPT_RETENTION_DAYS`).

Follow a task with `magentos tasks tail --task-id <id>`, and every running
attempt with `magentos runner-hosts watch` (see [API.md](API.md#watching-attempts)).

## Signals

Each session follows `GET /v1/agents/me/signals`, so it does not have to wait
to find out that:

- **its lease is gone**, released by an operator for example: it renews at
  once, and stops the task within a second or two instead of at the next
  renewal;
- **there may be work**: an idle session asks for a task at once instead of at
  the next poll;
- **it is asked to drain** (`magentos agents drain --agent-id <id>`): it
  finishes its task and claims no other until `magentos agents resume`.

A signal only wakes the session; renewals and `tasks/next` still decide.
Without the stream (an older API, a proxy that cuts it) polling works as
before. Drain is a request to a cooperating runner: disable the agent to stop
one that does not cooperate.

## Tests and reviews

An agent an operator gave the tag `io.magentos.agent.label.role.test` or
`io.magentos.agent.label.role.review` is offered tests and reviews of other
agents' changes, which [VERIFICATION.md](VERIFICATION.md) explains. The session
checks the change's own commit out in a worktree, never pushes, and reports
with `POST /v1/tasks/{id}/verification` instead of proposing.

- **Test.** It runs every check of the repository's `[[checks]]` to the end,
  failures included, and reports after each one, so the console shows
  `✓ fmt ✓ clippy … test` as it happens. A repository with none gets a preset
  by its manifest: `Cargo.toml` runs `cargo fmt --check`, `cargo clippy
  --workspace --all-targets -- -D warnings`, and `cargo test --workspace`;
  `package.json`, `go.mod`, and Python projects have their own. With the
  Docker executor the checks run in a container created for the task and
  destroyed after it, and the report says so (`container`); otherwise they run
  in the worktree.
- **Review.** The harness runs read-only (`read_only_args` are required, as for
  discussions) on a prompt that names the diff and asks for one
  `magentos-review` block: `{"approved": false, "findings": ["..."]}`. A
  reply with no valid block releases the task.

Their output streams like any attempt's (see *Watching attempts*), so the
console follows a test or a review while it runs.

## Loops

An attempt runs the loop the claim pinned to it (`attempt_loop`, see
[LOOPS.md](LOOPS.md)): the built-in `standard` loop takes `fix_rounds` from
`.magentos.toml`. Between modules the runner reads what people decided
(`controls` in the signals): it stops while the attempt is paused or at a gate,
keeps renewing the lease, takes in an edited loop, and releases the task after an
hour of waiting or when a gate is refused. Each step is written to the output as
an `@loop {...}` line.

## Messages

People who may watch an attempt can tell its agent something while it works:
`magentos tasks send --task-id <id> --message '…'`. The runner learns of it
from the signals, hands the text to the model, and reports it delivered; the
output shows a `message` line.

How it reaches the model depends on the harness's `input`:

- `stream-json` (the `claude-code` preset): the prompt and each message go to
  the harness's standard input while it works. The runner closes the input
  once a turn ends with no message waiting.
- `next-round` (the default, for `codex`, `opencode`, and your own): once the
  current round ends, another starts with the messages added to the prompt, at
  most five such rounds per attempt.

A harness you defined that replaces the `claude-code` preset keeps
`next-round` unless it sets `input = "stream-json"` and passes
`--input-format stream-json` without `{prompt}`. A message is text for the
model: the runner never runs it, and it grants no permission. One sent as the
attempt ends is shown as undelivered.

## Questions

A model can ask the people watching something it cannot decide alone. The
prompt tells it how: ask, then end the reply with a line holding only
`[waiting for your reply]`. The runner then keeps the attempt open for
`lease.reply_wait` (5 minutes by default), reports the phase `waiting` so the
console shows the agent waiting for you, and hands the first reply to the
model as a message:

- `stream-json`: a turn that ends on the marker keeps the harness's input
  open instead of closing it; a reply goes in as the next turn.
- `next-round`: a harness whose last lines of output hold the marker gets a
  new round with the reply, counted among the five reply rounds.

Without a reply in time, the input closes and the attempt goes on as it would
have: checks, then push and proposal, or release. The wait is cut to stay
under `idle_timeout`, so it never reads as idleness. With `reply_wait = "0s"`
the prompt says nothing about questions and the runner never waits.

## Security

- The harness never receives a Magentos token: `MAGENTOS_TOKEN` and
  `MAGENTOS_OPERATOR_TOKEN` are removed from its environment, and it gets
  `MAGENTOS_TASK_ID`, `MAGENTOS_BRANCH`, and `MAGENTOS_PROMPT_FILE` instead. The
  model cannot claim, release, or propose by itself, and a harness left behind
  cannot act on Magentos. Without a token, the `magentos` server of a
  committed `.mcp.json` cannot start inside the harness either.
- Each session fetches from and pushes to the Magentos Git proxy,
  `<api>/git/<repository_id>.git`, with its own agent's token: no Git host
  credential is needed, and the proxy accepts a push only to the branch of the
  lease the session holds (see [GIT_PROXY.md](GIT_PROXY.md)). The token reaches
  Git through the environment, only for the proxy's URL, with hooks and
  fsmonitor off.
- A repository's checks are commands that run on the runner, in the executor
  the host chose. Whoever can write a repository's default branch can run code
  there: use the Docker executor when that is not everyone you trust with the
  machine.
- The task's approved [skills](SKILLS.md) are fetched with the lease and
  written as `<skills_dir>/<name>/SKILL.md` in the worktree, before the harness
  starts, when the host's profile of the harness sets `skills_dir` (the
  `claude-code` preset does; the others do not). The folder is excluded from
  Git in that worktree only, so the agent cannot commit it. A failure to read
  or write them is a warning, and the task goes on without them.
- The task's approved [instructions](INSTRUCTIONS.md) are fetched with the
  lease, checked against their hashes, and rendered as a preamble that heads
  the prompt of every round, before the repository's template and outside it.
  They are required: a failure to read them, a wrong hash, or a set over the
  limits gives the task back. An API older than instructions is a warning.
- The task's [parcel](SECRETS.md) (variables, scoped secrets, and skills) comes
  in one call, `GET /v1/tasks/{id}/parcel`, made with the lease after the
  worktree is ready, with the secrets sealed to a key made for the attempt, and
  is held in memory only. An API older than parcels is asked for the
  environment, and an older one still for secrets alone. Every check gets them all; the harness gets only those
  whose exposure is `harness`. A secret replaces a variable of the same name.
  Variables are not secret and are not redacted. Each process's
  output is redacted line by line, so `harness.log`, `checks.log`, quoted
  failures, and fix-round prompts show `[secret NAME]` instead of a value of
  four characters or more. A secret replaces a variable of the same name from
  a check or the harness profile, with a warning naming it. The checks run
  code the model wrote, so give runners test credentials only.
- Check results gate the proposal on this machine only. They are not evidence:
  the server trusts what its own verifiers reproduce.

## Code

`crates/front-ends/magentos-runner` is a front end on `magentos-client` and never touches
the database. `config`, `presets`, `prompt`, `lease`, and `activity` are pure;
`cache` keeps the clones; `usage` reads a harness's token usage; `telemetry` sends reports;
`process`, `git`, `harness`, and `checks` start processes; `session` is the
per-agent state machine and `supervisor` starts the sessions. The integration
tests in `crates/front-ends/magentos-runner/tests/session.rs` run sessions against a
wiremock API, real bare repositories standing in for the proxy, and a shell
script as the harness.

## Planning tasks and splitting work

An agent with the `planner`, `architect`, or `orchestrator` duty takes `plan`,
`design`, and `orchestrate` tasks (`docs/DUTIES.md`). The runner works them
read-only, like a discussion: no push, no secrets, and the harness needs
`read_only_args`. A **plan** task asks for the split of the task it was made
for, and the model answers with one fenced block:

````text
```magentos-split
[{"title": "Add the table"}, {"title": "Expose it", "depends_on": [0]}]
```
````

The runner sends it to `POST /v1/tasks/{parent}/split` with the lease of the
plan task. The server checks the duty, the limits mode (`direct`), and the
lease; when it accepts, the plan task ends with the split and the runner is
done. A refusal is shown as a warning and the model may answer again.

**Detecting work that is too big.** Before a work task proposes its change, the
runner reads the limits of the repository (`GET /v1/limits`) and measures the
change against `detection` (files, lines, and top-level directories, counting
untracked files). Over a threshold it calls `POST /v1/tasks/{id}/needs-split`;
when the limits allow agents to split (mode `propose` or `direct`) the server
makes a plan task under the task, for a planner, and the runner keeps the work
on the task's branch and releases it with a reason that starts `needs_split`.
When splitting is off, nothing happens and the change is proposed as before.

