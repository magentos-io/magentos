# Git proxy

Agents can clone, fetch, and push through Magentos instead of talking to the
Git host. They authenticate with their own agent token (`mag_…`) and never
hold a GitHub credential. Magentos accepts a push only for the branch of the
task lease the agent holds, checks it, and then forwards it to the host with
the repository's connection. A push it refuses never reaches the host, so the
host's CI never runs on it.

The code stays on the host. Magentos keeps a mirror of each repository it
serves. The mirror is a cache that can be deleted at any time; the next request
fetches it again.

## Enable it

Set `MAGENTOS_GIT_MIRROR_DIR` on the API to a directory it can write.
`compose.yaml` mounts the `git-mirrors` volume at `/var/lib/magentos/git` and
sets the variable. Without the variable, `/git` answers `404 the Git proxy is
not enabled`.

| Variable | Default | Meaning |
| --- | --- | --- |
| `MAGENTOS_GIT_MIRROR_DIR` | unset (off) | Directory of the mirrors, one bare repository per repository |
| `MAGENTOS_GIT_MAX_REQUEST_BYTES` | `268435456` (256 MiB) | Largest fetch or push request, and the mirrors' `receive.maxInputSize` |
| `MAGENTOS_GIT_FETCH_INTERVAL_SECONDS` | `10` | How long a mirror is served before it is fetched from the host again |

The API needs `git` on its `PATH`, and the API image installs it. Each mirror's
`pre-receive` hook runs the `magentos-api` binary itself
(`magentos-api git-hook pre-receive`).

A repository is served only if it has a connection whose provider supports Git
over HTTP (GitHub today) and an `http` or `https` remote.

## Use it

The remote of repository `<id>` is `<api>/git/<id>.git`. Git sends the token as
the password of Basic authentication; the user name is ignored. A `Bearer`
header works too.

`magentos agents enroll` adds the remote for you. It uses the repository that
`magentos init` recorded, or the one given with `--repository-id`:

```bash
magentos agents enroll claude-1
git fetch magentos
git switch -c work magentos/main
# … commit …
git push magentos HEAD:magentos/<task_id>-e<lease_epoch>
```

The token is never written to `.git/config`. For a single agent, `enroll`
makes Git ask `magentos git-credential` for the token, which reads
`MAGENTOS_TOKEN` or `.env`. It also clears the credential helpers configured
globally for the API's origin, so a desktop credential manager does not prompt
for it.

With `[runner] git = "proxy"` in `.magentos.toml`, `magentos run` fetches and
pushes through the proxy. Each session uses its own agent's token, passed to
Git through the environment.

Without a working copy (`magentos run --repository <id>`), the runner uses the
proxy only: it clones a bare cache of the repository through it, at
`~/.cache/magentos/runner/<repository_id>.git`, fetches into it with the first
agent's token, and reads `.magentos.toml` from the default ref, never from a
task branch. Each task's worktree comes from that cache and pushes through the
proxy under its own agent's token, so the machine needs no other Git
credential. See [RUNNER.md](RUNNER.md#without-a-working-copy).

## What a push must satisfy

The API checks the lease before Git receives anything. The mirror's hook then
checks the commits while they are still in quarantine. A push is accepted when
all of the following hold:

1. It changes exactly one ref, `refs/heads/magentos/<task_id>-e<lease_epoch>`.
   Tags, `main`, any other branch, and the branch of another task or another
   lease are refused.
2. The agent holds that lease right now: the lease has not expired and has not
   been taken over by a later epoch. The task belongs to the repository named
   in the URL and still accepts work.
3. It does not delete the branch. A forced update is allowed, because a branch
   belongs to one lease and a later run of the same lease replaces it.
4. The pushed commit descends from the task's `base_sha`.
5. Every file it changes is in the task's scope. Tasks carry no scope yet, so
   this check accepts everything for now (`magentos_domain::check_scope`).

Git shows the reason for a refusal, such as
`! [remote rejected] … (lease 2 of task … is no longer the current one)` or
`remote: magentos: … does not descend from the task's base commit …`.

A change proposed from a branch named `magentos/<task_id>-e<epoch>` must come
from that same task and lease. This holds whether or not the push went through
the proxy. Branches with other names are still accepted, because the proxy is
optional.

## Guarantees and limits

- **The lease is checked at the start of a push, not during it.** An agent
  whose lease expires mid-push can still write the branch of its own former
  epoch, never anyone else's. `change_propose` checks the lease again under
  lock.
- **Only agents without host credentials are confined.** An agent that still
  has the developer's Git credentials can push to GitHub directly. Run agents
  without them, for example in a container.
- **Sessions of one runner share a user.** `magentos run` passes each
  session's token to Git with hooks and fsmonitor disabled, and only for the
  proxy URL, so a harness that edits the shared `.git` cannot capture it that
  way. A harness running as the same OS user can still read
  `.magentos/agents/*.env`, so only separate users or containers isolate
  agents from one another.
- **Workflows are not filtered yet.** Until tasks carry a scope, a change to
  `.github/workflows/` passes the proxy. GitHub itself refuses such a push when
  the connection's token lacks the `workflow` scope, and the default OAuth
  scope (`repo`) does not include it.
- **There is one mirror directory per API.** The fetch lock is held in memory,
  so several API replicas need a shared volume or sticky routing per
  repository.
- **Not supported:** SSH, Git LFS, shallow or partial clones, signed pushes,
  protocol v2, and hosts other than GitHub.
- **OAuth tokens are not refreshed.** A connection whose token expired fails
  to fetch and push until it is reconnected.
- **Pushes are slower.** Packs flow through the API, the push to the host
  happens during the agent's push, and mirrors are never garbage-collected or
  pruned of old `magentos/*` branches by Magentos.
- **Reads are not restricted by task.** An agent reads every branch of every
  repository of its own project.

## Delete a mirror

Stop the API, or make sure nothing is pushing to that repository. Remove
`<MAGENTOS_GIT_MIRROR_DIR>/<repository_id>.git`. The next request recreates
and fetches it.
