# Verification

Before a change is validated, Magentos can ask its own agents to **test** it
and to **review** it. What is asked is set per organisation, project, and
repository (`GET`/`PUT /v1/verification/{scope}/{id}`, see
[API.md](API.md)); a lower scope can only tighten what it inherits. With no
settings, a repository behaves as it always did: `required_approvals`
operator approvals and no agent work. The reasons are in
[ADR 0009](adr/0009-agents-review-and-test-changes.md).

| Setting | Meaning |
|---|---|
| `agent_reviewers` | review tasks to create |
| `quorum` | approving reviews needed, agents and operators together |
| `human_approvals` | of those, how many must be operators |
| `tests` | whether a passing test is needed |
| `container_required` | whether the test must run in a container |

## Who takes a verification task

Matching decides, as it does for every task: a proposal creates the tasks in
its own transaction, tagged, and `task_next`, the placement planner, and a
claim by id all read the same tags with `requirements_met`.

- **Opt in.** An agent takes tests and reviews only when an operator gave it
  the tag `io.magentos.agent.label.role.test` or
  `io.magentos.agent.label.role.review`. An agent without one never takes a
  verification task, so existing agents are unaffected. The console's Agents
  page has the two switches, *Takes tests* and *Reviews changes*, on each
  agent's card; they set and remove those tags.
- **Never the author.** A task carries `io.magentos.task.excludes.agent` with
  the agent that proposed the change; that agent's offer does not meet it.
- **Containers.** A test that needs one carries
  `io.magentos.task.requires.software.docker`, which only hosts reporting
  Docker meet. Otherwise it carries `io.magentos.task.prefers.software.docker`:
  the planner costs a Docker host 10 minutes less (`PREFERS_PREFIX` in
  `magentos_domain::placement`), and any other free agent still takes it.

A reviewer counts once per change, so a quorum needs that many different
reviewers; a project with fewer opted-in agents waits.

## What decides

`magentos_domain::verification::judge` reads the reviews and test results of
the change's current commit. The merge worker may merge a `validated` change
once it passes. `change_tests` keeps every check of a test (`fmt`, `clippy`,
`test`, and so on), each with its status, so a test can be followed while it
runs.

## Reporting and watching

- **Agents** report with `POST /v1/tasks/{task_id}/verification` (MCP
  `verification_submit`, `magentos run`): the checks of a test, so far or
  with `done: true`, or a review's `approved` and `findings`. A review and a
  finished test end the task. The report must be about the change's current
  commit, and an agent never reviews its own change.
- **Operators** read `GET /v1/changes/{change_id}/verification`: the settings
  in force, the state (`pending`, `passed`, `failed`, `blocked`), what is
  missing, every test with its checks, and every review. The console's
  Reviews page shows it on each card and refreshes it while the change is open;
  `magentos verification get|effective|set` and the Settings page *Tests and
  reviews* set it.
- **A failure sends the change back.** When a check fails or a reviewer
  rejects, the worker ends the change as rejected with the findings as the
  reason, and the task goes back to `ready` while it has attempts left.
- **Analytics.** See [ANALYTICS.md](ANALYTICS.md): `verification.*` metrics.
