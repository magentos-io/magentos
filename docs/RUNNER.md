# Agent runner

`magentos run` starts coding-agent harnesses (Claude Code, Codex, opencode, or
any command) on the tasks of a working copy and keeps the Magentos protocol for
them. The model only reads, codes, tests, and commits. The runner claims the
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

1. **Claim** with `POST /v1/tasks/next`, restricted to the repository of
   `.magentos/project.json` (`repository_id`), so a task of another repository
   of the project never spends one of its attempts here. With no task ready,
   wait `poll_interval` (30 s, give or take a fifth) and ask again.
2. **Prepare** a worktree in `.magentos/worktrees/<task>-e<epoch>` on the
   branch `magentos/<task>-e<epoch>` at the task's `base_sha`, fetched first
   (from `runner.remote`, or through the Git proxy with `git = "proxy"`). The branch name carries the lease epoch, so a session that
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
`--max-tasks` tasks, or when the harness died within 20 seconds twice in a
row: a missing program or a bad configuration would otherwise spend the
attempts of the whole backlog.

Sessions start two seconds apart. Before its first claim, each one pushes what
an earlier run left in its worktree and gives back the leases its agent still
holds on the repository's tasks, which only a run that was killed can leave.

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
the repository it has a copy of. A failure earns one warning per outage.

The host also sends its `[runner.offer]`: the repositories, priorities, and
waits it accepts. The planner never reserves a task for the host outside it
(see [PLACEMENT.md](PLACEMENT.md)).

`--no-host` registers and reports nothing. A server that refuses the registration, or an
older one without runner hosts, only earns a warning: the sessions work as
before.

## Without a working copy

`magentos run --repository <id>` needs no checkout. It keeps a bare clone of
the repository in `~/.cache/magentos/runner/<id>.git` (or `--cache-dir`),
fetched through the [Git proxy](GIT_PROXY.md) with an agent's token, and runs
each task in a worktree of it, as above. No Git host credential is needed.

```bash
magentos run --repository <id> --agents-dir ~/agents/acme-app --agents 3
```

- The agents' credentials files come from `--agents-dir`, `.magentos/agents`
  of `--dir` by default; `magentos agents enroll` writes them.
- `.magentos.toml` and its prompt template file are read from the
  repository's **default branch**, fetched again at each start, never from a
  task branch, which a harness could write. `--config` uses a local file
  instead. Without either, the defaults apply.
- Fetches and pushes always go through the proxy (`git = "proxy"`), each
  session with its own agent's token; `runner.remote` is not used.
- The cache holds the worktrees and the sessions' records under its
  `.magentos/`, and survives between runs, so later starts fetch only what is
  new.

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

## `.magentos.toml`

The configuration is read from the working copy (`--config` names another
file), never from a task branch, so a model cannot change the checks it is
judged by. Every section is optional: without a file, a session runs the preset
its agent's `harness` profile names, with no checks and the built-in prompt.
Unknown keys are refused. Durations take seconds (`30`) or a unit (`30s`,
`10m`, `1h`).

```toml
version = 1

[runner]
agents = 3                          # default of --agents
remote = "origin"                   # must be the task's repository
git = "direct"                      # direct | proxy
worktree_dir = ".magentos/worktrees"
poll_interval = "30s"
max_parallel_checks = 1             # sessions running their checks at once
keep_worktree = "on-failure"        # never | on-failure | always
commit_leftovers = true             # commit what the model left before pushing
commit_hooks = false                # run the repository's commit hooks on those commits
telemetry = true                    # report phases, checks, and tokens to analytics

[runner.executor]
kind = "host"                       # host | docker
# image = "ghcr.io/acme/dev:1"      # required with kind = "docker"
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

# Adds a harness, or replaces a preset of the same name. The key is the
# agent's `harness` profile.
[harness.claude-code]
command = ["claude", "-p", "{prompt}", "--output-format", "stream-json", "--verbose",
           "--permission-mode", "acceptEdits", "--strict-mcp-config"]
model_args = ["--model", "{model}"]       # added when the agent declares a model
allow_args = ["--allowedTools", "Bash({command}:*)"]  # once per allowed command
prompt_via = "arg"                        # arg | stdin | file
env = { }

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
template_file = ".magentos/prompt.md"     # or template = """..."""
fix_rounds = 1
```

Placeholders of a harness command: `{prompt}`, `{prompt_file}`, `{model}`,
`{worktree}`, `{task_id}`, and `{branch}`. With `prompt_via = "stdin"` the
prompt is written to the harness's standard input; with `file`, pass
`{prompt_file}` yourself.

`allow_args` is for harnesses that ask permission per command: it is repeated
for `git add`, `git commit`, `git status`, `git diff`, `git log`, and each
check's command line, so the model can test and commit. It never allows
`git push`.

Presets, used when no `[harness.<name>]` has the agent's harness name:

| Name | Command |
| --- | --- |
| `claude-code`, `claude` | `claude -p {prompt} --output-format stream-json --verbose --permission-mode acceptEdits --strict-mcp-config`, with `--model` and `--allowedTools` |
| `codex`, `codex-cli` | `codex exec --sandbox workspace-write {prompt}`, with `--model` |
| `opencode` | `opencode run {prompt}`, with `--model` |

### Prompt template

`{{name}}` inserts a variable; an unknown one is refused when the
configuration loads. The built-in template is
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

## Docker executor

With `[runner.executor] kind = "docker"`, each task runs in a container of
`image`, started when its worktree and secrets are ready and removed before
the runner publishes:

- The container mounts the worktree, the repository's Git directory (commits
  go there), and the task's run directory (its prompt, read-only), each at its
  own path, plus `mounts`. It runs as the runner's user, on `network` when set.
  The image's entrypoint is replaced by `sleep`: the image needs `sleep`, `sh`
  for shell checks, and what the harness and the checks run, Git included.
- **The capacity the task reserves becomes the container's limits**:
  `io.magentos.task.requires.capacity.memory` becomes `--memory`, `cpu`
  becomes `--cpus`, and `gpu` becomes `--gpus` (rounded up). The reservation
  the server counted on the [runner host](#runner-host) is what the kernel
  enforces.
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
magentos-runner` also runs a task in a container.

## Files

```text
.magentos/agents/<name>.env           credentials of one agent (0600, git-ignored)
.magentos/runs/<name>/current.json    the task in progress, to clean up after a crash
.magentos/runs/<name>/<task>-e<epoch>/
  task.json                           the task as claimed
  prompt.md                           the rendered prompt
  harness.log                         the harness's output
  checks.log                          the checks' output
.magentos/worktrees/<task>-e<epoch>/  the worktree
```

`enroll` git-ignores the three directories.

## Telemetry

With `runner.telemetry = true` (the default), each session tells the
[analytics service](ANALYTICS.md#reports-from-runners) how its attempts go,
under the agent's own token:

- how long each phase took and whether it succeeded: `clone` (fetching the
  base commit), `prepare` (the whole preparation, worktree included),
  `harness` (each round), `checks` (each round's checks), and `push`;
- each check run, by its name in this file;
- the model tokens the harness used, read from its log. Only Claude Code's
  `stream-json` output says, so other harnesses report no usage.

Reporting never slows or fails a task: reports wait in a queue of 512 that
drops what overflows, with a warning, and leave in batches every two
seconds. A deployment without analytics answers that it has none, and the
session stops reporting until its next task. When a task ends, the session
waits at most five seconds for its last reports to leave.

Analytics records these as `reported`, not observed, and uses them for
display and cost only: what a runner says never decides where a task goes.

## Security

- The harness never receives a Magentos token: `MAGENTOS_TOKEN` and
  `MAGENTOS_OPERATOR_TOKEN` are removed from its environment, and it gets
  `MAGENTOS_TASK_ID`, `MAGENTOS_BRANCH`, and `MAGENTOS_PROMPT_FILE` instead. The
  model cannot claim, release, or propose by itself, and a harness left behind
  cannot act on Magentos. Without a token, the `magentos` server of a
  committed `.mcp.json` cannot start inside the harness either.
- With `git = "direct"` (the default), the runner fetches and pushes through
  `runner.remote` with the developer's own Git credentials, which the harness
  inherits too. Run it only where those credentials may write to the
  repository's branches.
- With `git = "proxy"`, each session fetches from and pushes to the Magentos
  Git proxy, `<api>/git/<repository_id>.git`, with its own agent's token, and
  `runner.remote` is not used: no Git host credential is needed, and the proxy
  accepts a push only to the branch of the lease the session holds (see
  [GIT_PROXY.md](GIT_PROXY.md)). The token reaches Git through the
  environment, only for the proxy's URL, with hooks and fsmonitor off.
- The task's [scoped secrets](SECRETS.md) are fetched with the lease after
  the worktree is ready and held in memory only. Every check gets them all;
  the harness gets only those whose exposure is `harness`. Each process's
  output is redacted line by line, so `harness.log`, `checks.log`, quoted
  failures, and fix-round prompts show `[secret NAME]` instead of a value of
  four characters or more. A secret replaces a variable of the same name from
  this file or the harness profile, with a warning naming it. The checks run
  code the model wrote, so give runners test credentials only.
- Check results gate the proposal on this machine only. They are not evidence:
  the server trusts what its own verifiers reproduce.

## Code

`crates/front-ends/magentos-runner` is a front end on `magentos-client` and never touches
the database. `config`, `presets`, `prompt`, `lease`, and `activity` are pure;
`usage` reads a harness's token usage; `telemetry` sends reports;
`process`, `git`, `harness`, and `checks` start processes; `session` is the
per-agent state machine and `supervisor` starts the sessions. The integration
tests in `crates/front-ends/magentos-runner/tests/session.rs` run sessions against a
wiremock API, a real Git repository with a bare `origin`, and a shell script as
the harness.
