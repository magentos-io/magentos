# Guardrails

A guardrail is a rule the control plane enforces on what agents may do. It is
a **condition tree** and an **effect**: when the tree holds at a **moment** of
a task's life, the effect applies. The runner never enforces anything; the API
and the worker judge, and a runner is not trusted to.

```yaml
guardrails:
  - name: protect-infra
    description: Agents do not change infrastructure.
    moments: [propose]
    when:
      type: all
      of:
        - type: path_matches
          pattern: infra/**
        - type: actor_kind
          is: agent
    then: { type: deny }
```

## The document

A scope (an organisation, a project, or a repository) keeps one document. JSON
is canonical and YAML is another syntax of the same document; one validator in
`magentos-contracts` reads both. Unknown keys are refused. At most 50
guardrails per document, 5 levels deep and 32 nodes per tree; names are unique.

**Nodes.** `all`, `any` and `not` group; the leaves are a closed list, with
globs only (`*` and `?` stay within a path segment, `**` crosses them) and no
expression or script:

| Leaf | Holds when | Moments |
|---|---|---|
| `ref_matches {pattern}` | the target ref matches | all |
| `actor_kind {is}` | the actor is `agent`, `user`, or `operator` | all |
| `path_matches {pattern}` | a changed path matches | `propose`, `integrate` |
| `change_size_over {files, lines}` | the change touches more files or lines | `propose`, `integrate` |
| `check_status {name, is}` | a check is `passed`, `failed`, or `missing` | `integrate` |

A guardrail may only name moments at which all its leaves have their facts;
validation says which does not.

**Effects.** `deny`, `require_approval`, `require_check {name}`, `warn`.
`require_approval` takes three minimums, each 0 to 10 and at least one above 0:
`humans` approvals from operators, `agents` approvals from agent reviewers, and
`approvals` of any kind. The change needs the most of `approvals` and of
`humans` plus `agents`, so `{ humans: 1, agents: 1 }` wants one of each, and
`{ approvals: 2, humans: 1 }` is met by an operator and any one other
reviewer. When several guardrails apply, each minimum takes the highest value
asked, per kind. Only approvals that stand count: those of the change's
current commit, a reviewer's last review, never the author's own.

```yaml
then: { type: require_approval, humans: 1, agents: 2 }
```

A document written with `approvals: 2` alone keeps its meaning. Several guardrails can apply; a denial beats a requirement, which beats
a warning, so the order of guardrails never matters.

**Moments.** `propose` judges a change before it is recorded; a denial is `403`
and nothing is recorded. `integrate` judges it before the merge, after the
checks passed: a denial rejects the change, and a requirement waits (without
using up delivery attempts) until the approvals or checks are there. `claim`
is accepted in documents (for rules about ref and actor) but nothing judges
at a claim yet, so such a guardrail has no effect today.

## Inheritance

Guardrails apply from the organisation to the project to the repository: a
lower scope adds rules and never removes or relaxes one it inherits.
Guardrails sit under the host's policy, as every repository setting does
([ADR 0006](adr/0006-repositories-do-not-configure-the-host.md)): they cannot
widen what a runner may do.

## Fail closed

When the Git host lists too many files to judge a change, a change under
guardrails is denied rather than judged on a partial list.

## Authoring and trying

```bash
magentos guardrails validate --file rules.yaml
magentos guardrails set --scope project --id <id> --file rules.yaml
magentos guardrails simulate --scope project --id <id> --moment propose \
  --path infra/main.tf --actor agent [--draft rules.yaml]
magentos guardrails get --scope project --id <id>
```

`validate` also warns about shapes that never do what they seem to: a repeated
sibling, a condition and its negation in one group, a double negation, a
group of one, a pattern that matches everything.

The `simulate` answer holds the verdict and the result of every node of every
tree (`matched`, `not_matched`, or `skipped` when an earlier sibling settled
the group), so the reason for a decision reads off the tree.

## Events

`io.magentos.guardrail.set_changed.v1` and `io.magentos.guardrail.evaluated.v1`
(see [events](events/README.md)). The second carries the per-node results that
analytics learns from.

## Insights on the tree

Analytics (see [ANALYTICS.md](ANALYTICS.md)) keeps what every node found in
each judgement, so a tree can be read against what really happened: query
`guardrail.node_matches` and `guardrail.node_evaluations` by `guardrail` and
`node`. A node that was looked at often and never held is a dead node; one that
always held decides nothing. The console does not paint these on the tree yet;
`magentos analytics query` answers them today. Without analytics, `validate`
still reports the structural findings above.

## In the console

Guardrails are in **Inventory** (`/inventory?kind=guardrails`), for the scope
picked above the list. The page opens on a table of the rules with their effect,
moments, and, with analytics, how often each judged and held. Opening a rule
puts the list beside it: its card, built with the condition tree, and **Try a
change**, which judges a described change with `simulate`. **New guardrail** is
a wizard: start from a preset (protect a branch, review sensitive paths, limit
change size, require a check), a blank rule, or an imported document (JSON or
YAML, pasted or uploaded, checked by `validate` as it is typed); adding it saves
the scope's document. **Whole document** edits the document as text. Unsaved
changes wait in one bar that saves the document of the scope as a new version.
