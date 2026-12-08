# Placement

Placement decides which runner slot each ready task goes to. A project says
what it values in a **placement policy**; each runner host says what it
accepts in its **offer**. The planner weighs every possible placement by the
policy, never outside an offer, and reserves tasks for slots. Agents still
pull their work: a reservation only decides what `task_next` hands them.

## The cost of a placement

Each placement of a task on a slot costs a number of minutes, the sum of five
weighted terms and the rules:

| Term | Minutes | From |
| --- | --- | --- |
| `start_delay` | until the slot is free; 0 when idle | the claim time of the slot's lease plus the expected duration; a fresh report that the slot is idle makes it 0 |
| `cold_start` | to prepare a repository the host has no copy of (2 minutes) | the host's reported copies |
| `failure` | chance of failure × the attempt's duration | the success and duration estimates |
| `load` | the host's busy share × 10 (a full host is 10 minutes) | the host's live leases, all projects together |
| `cost` | the attempt's price × 10 (a dollar is 10 minutes) | nothing yet: prices are reported, so the term is 0 |

Estimates are [analytics](ANALYTICS.md)' `attempt_duration` and
`attempt_success` for the agent and the repository, from facts the server
observed only: a runner cannot buy itself work by reporting short durations
or cheap attempts. The worker reads them with a
[service key](IDENTITY.md#service-keys) that may read analytics and nothing
else (`MAGENTOS_WORKER_ANALYTICS_URL` and `MAGENTOS_WORKER_ANALYTICS_TOKEN`). Without analytics, or when its answer is more than 15
minutes behind, an attempt is taken to last 30 minutes and never to fail, so
only waits, load, and rules order placements.

## The planner

The worker plans every project with enabled agents every 15 seconds
(`MAGENTOS_WORKER_PLACEMENT_SECONDS`):

1. It reads the ready tasks (at most 500, highest priority first), the
   project's enabled agents, and their hosts. A host's capacity counts the
   live leases of every project's agents on it.
2. A task may go to a slot whose agent meets its
   [requirements](API.md#tasks), whose host's offer accepts it, whose rules
   allow it, and that frees within `reservation_window_seconds`.
3. Tiers of effective priority are matched in turn, highest first: within a
   tier, the assignment of least total cost (the Hungarian method), then the
   tasks a host lacks the capacity for move to the cheapest slot left that
   fits, or wait. A lower tier never takes a slot from a higher one.
4. A task keeps its current reservation unless another slot is cheaper by
   `switch_margin`.

Each placement becomes a reservation for one minute, renewed by every round
that keeps it. `POST /v1/tasks/next` hands an agent its reservations first,
then any task reserved for no one, and never a task reserved for another
agent while that reservation lasts. A claim, by anyone, ends the reservation;
so does a round that no longer places the task. A planner that stops leaves
agents to pick first come, first served within a minute.

A reservation made or moved emits `io.magentos.task.reserved.v1` with its cost
breakdown, and `GET /v1/tasks/{task_id}` shows the live one as `reservation`:
the agent, its host, the policy version, the cost, and when it lapses.

### Seeing it

- `magentos runner-hosts list` (and `get --host-id`) shows each host's
  capacity, offer, agents, and availability while fresh; the console's
  *Agents* screen lists the project's hosts with their busy slots.
- `magentos tasks get`, the console's task page, and the TUI's task screen
  show a task's requirements and its reservation, with the cost term by term.

### Trying a policy

```bash
magentos projects simulate-placement --project-id <id> --policy pack.toml --seed 7
```

`POST /v1/projects/{project_id}/placement/simulate` with `{"policy": {...},
"seed": 7}` (both optional; operators) answers what the planner would reserve
now: each placement with its agent, host, effective priority, and cost, the
tasks left waiting, and whether analytics' estimates were used (read with the
caller's own token). It writes nothing. The same seed gives the same
exploration draws.

## The policy

`PUT /v1/projects/{project_id}/placement-policy` (operators), or from a TOML
file:

```bash
magentos projects set-placement-policy --project-id <id> --file placement.toml
magentos projects placement-policy --project-id <id>
```

```toml
strategy = "balanced"            # fastest-start | affinity | pack | spread | balanced
reservation_window_seconds = 300 # how far ahead a task may wait for a busy slot, at most 3600
switch_margin = 0.1              # a new placement must be 10% cheaper to replace a reservation
exploration = 0.05               # share of placements that sample the estimates

# [weights]                      # replaces the strategy's weights, each from -100 to 100
# start_delay = 1.0
# cold_start = 1.0
# failure = 1.0
# load = 0.5
# cost = 0.5

[aging]                          # waiting tasks rise: +1 priority per 30 minutes, at most +20
minutes = 30
max_boost = 20

[[rules]]                        # urgent tasks prefer idle slots: 20 minutes cheaper
effect = "prefer"
weight = 2
when = { min_priority = 50 }
slot = { idle = true }

[[rules]]                        # ML tasks only go to GPU hosts
effect = "require"
when = { tags = { "kind" = "ml" } }
slot = { facts = { "hardware.gpu" = "" } }
```

Every field may be left out. Each `PUT` of a different policy adds a version,
from 1; setting the same policy again adds none. A project that never set one
has the defaults as version 0. `io.magentos.project.placement_policy_set.v1`
carries each new version.

### Strategies

| Strategy | `start_delay` | `cold_start` | `failure` | `load` | `cost` | Effect |
| --- | --- | --- | --- | --- | --- | --- |
| `fastest-start` | 1 | 1 | 0.2 | 0 | 0 | the first free slot, warm or not |
| `affinity` | 0.3 | 3 | 0.5 | 0 | 0 | waits for a host that has the repository |
| `pack` | 0.5 | 0.5 | 0.5 | −1 | 0.2 | fills busy hosts, so idle ones can stop |
| `spread` | 0.5 | 0.5 | 0.5 | 2 | 0 | keeps room on every host |
| `balanced` | 1 | 1 | 1 | 0.5 | 0.5 | a bit of each (the default) |

### Rules

A rule applies to the tasks its `when` matches: `min_priority` and
`max_priority` (effective, after aging) and `tags` (an empty value matches
any). It acts on the slots its `slot` matches: `idle`, `warm` (the host has
the task's repository), `harness`, `model`, and the host's `facts`, such as
`hardware.gpu` or `software.rust` (an empty value matches any).

- `require`: only matching slots may take the task. It has no weight.
- `prefer`: a matching slot costs `weight` × 10 minutes less (weight 1 by
  default, at most 100).
- `avoid`: a matching slot costs `weight` × 10 minutes more.

A policy has at most 32 rules. Rules shape where work goes among the agents
that may take it; they never let an agent take a task whose requirements it
does not meet.

### Aging and exploration

With `aging`, a task's effective priority rises by one for every `minutes` it
waits, up to `max_boost`, so a steady flow of urgent work cannot starve the
rest. `exploration` is the share of placements whose costs are sampled from
the estimates' distributions rather than taken at their expected values, so
every slot keeps producing the samples its estimates need; at most 0.5.

## The runner's offer

What a host accepts is set under `[runner.offer]` in `.magentos/runner.toml`
(or the file given with `--config`) and sent when the runner registers its host. No
policy overrides it:

```toml
[runner.offer]
repositories = ["0b9c…"]   # only these repositories' tasks; any when absent
min_priority = 10          # only tasks of at least this effective priority
warm_only = true           # only repositories the host has a copy of
max_wait_seconds = 120     # never wait longer than this for one of its slots
```

`repositories` also limits what the host's agents pull with
`POST /v1/tasks/next`, reservation or not; the other keys only limit the
planner's reservations.

`GET /v1/runner-hosts/{host_id}` shows the host's `offer`.
