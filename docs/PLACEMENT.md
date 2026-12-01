# Placement

Placement decides which runner slot each ready task goes to. A project says
what it values in a **placement policy**; each runner host says what it
accepts in its **offer**. The planner weighs every possible placement by the
policy, never outside an offer, and reserves tasks for slots. Agents still
pull their work: a reservation only decides what `task_next` hands them.

> The policy and the offer are stored and checked today. The planner that
> reserves tasks with them comes next; until then, tasks go first come,
> first served, among the agents that meet their
> [requirements](API.md#tasks).

## The cost of a placement

Each placement of a task on a slot costs a number of minutes, the sum of five
weighted terms and the rules:

| Term | Minutes | From |
| --- | --- | --- |
| `start_delay` | until the slot is free; 0 when idle | the server's leases and duration estimates; a runner's `busy_until` only brings it earlier |
| `cold_start` | to prepare a repository the host has no copy of | the prepare-time estimate |
| `failure` | chance of failure × the attempt's duration | the success and duration estimates |
| `load` | the host's busy share × 10 (a full host is 10 minutes) | the host's slots |
| `cost` | the attempt's price × 10 (a dollar is 10 minutes) | the cost estimate |

Estimates come from [analytics](ANALYTICS.md), from facts the server
observed only: a runner cannot buy itself work by reporting short durations.
The planner matches tasks to slots by least total cost, highest effective
priority first.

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

What a host accepts is set under `[runner.offer]` in `.magentos.toml` (or the
file given with `--config`) and sent when the runner registers its host. No
policy overrides it:

```toml
[runner.offer]
repositories = ["0b9c…"]   # only these repositories' tasks; any when absent
min_priority = 10          # only tasks of at least this effective priority
warm_only = true           # only repositories the host has a copy of
max_wait_seconds = 120     # never wait longer than this for one of its slots
```

`GET /v1/runner-hosts/{host_id}` shows the host's `offer`.
