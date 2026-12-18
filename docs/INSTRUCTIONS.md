# Instructions

An instruction is a named block of the system prompt that an organisation
keeps and that the agent **always** receives, at the head of its prompt. A
[skill](SKILLS.md) is a file the agent reads when it needs it; an instruction
is in the prompt whatever the harness, the template, or the task. Instructions
are managed by operators, through the API, the CLI
(`magentos instructions`), and the console's **Inventory**.

```markdown
## security

Never push secrets. Never print the content of a `.env` file.
```

The name (`security`) is the heading of the block: lowercase letters, digits
and single hyphens, at most 64 characters, the rule of skill names. It never
changes. The body is plain Markdown, no front matter, at most 16 KiB.

## Life of an instruction

Instructions follow the cycle of skills.

1. **Draft.** An instruction is created with a name, a description for
   people, and a body. No agent receives it yet.
2. **Scan.** `magentos instructions scan` runs the scan of skills on the body:
   what looks like a secret blocks approval, what a person should weigh is a
   warning.
3. **Approve.** `magentos instructions approve` approves the body as it reads
   now, by its content hash; one that changed since is refused. A new body is
   a new version and a draft again: tasks stop receiving it until it is
   approved again. A new description alone keeps it approved.
4. **Assign.** An instruction applies to its organisation, or to a project, a
   repository, or an agent of it.

## One block per name

The name is **not** unique in the organisation: two instructions may share
one, and that is how a lower node redefines a block. For the tasks of a node,
the blocks assigned to the node and the nodes above it (organisation, project,
then repository or agent) resolve to one per name, the most specific winning:
an agent's over a repository's over a project's over the organisation's.

- A node holds at most one block of a name (`409 INSTRUCTION_NAME_TAKEN`).
- **Lock.** Only the organisation's assignment can be locked
  (`assign --scope organization --lock`). A locked block cannot be replaced:
  assigning another block of its name to a project, repository, or agent is
  refused with `409 INSTRUCTION_LOCKED`, and so is locking a name that a lower
  node already redefines (take those assignments off first). Assigning it again
  without `--lock` unlocks it. A lock and a lower assignment of the same name
  cannot both pass: every change to a name in an organisation is serialized.

## Delivery

The agent holding a task's lease reads its blocks with
`GET /v1/tasks/{id}/instructions?lease_epoch=`: the approved blocks of its
organisation, project, repository, and own, one per name, in a fixed order —
the organisation's winners by name, then the others by name.

The runner renders them as a preamble, `## <name>`, a blank line, the body,
a blank line, for each block, and puts it before the prompt of every round,
fix rounds included. The preamble is outside the repository's template, and
`{{instructions}}` is not a template variable, so a repository can neither
drop nor replace a block. Unlike skills, instructions are required: when the
runner cannot read them, or a body does not match its approved hash, it gives
the task back with the reason. An API older than instructions answers `404`
with no `NOT_FOUND` code; the runner then warns and goes on without them.

A task receives at most 32 blocks and 32 KiB of rendered preamble, headings
included; server and runner count with the same rendering. Over the limit is
an error, never a cut: assigning a block that would put a node over is refused
with `422 INSTRUCTIONS_TOO_LARGE`, counting the block assigned as if it were
approved. A repository's blocks and an agent's meet only in a task, so that
pair is checked on delivery: the read is refused with the same code, and the
runner gives the task back until the assignments are fixed. The console's
gauge shows how full each node is.

The verification review and the discussion mode do not receive instructions
yet.

## Events

Changes are events of names, versions and hashes, never of text:
`io.magentos.instruction.{created,updated,approved,deleted}.v1` on the
instruction, `io.magentos.instruction.{assigned,unassigned}.v1` with the scope,
the node, and whether it is locked, and `io.magentos.instruction.delivered.v1`
on the task, naming each block handed over (`instruction_id`, `name`,
`version`, `content_hash`, `scope`, `scope_id`). A retried read on the same
lease adds no delivery event.

## In the console

Instructions are in **Inventory** (`/inventory?kind=instructions`), laid out
as skills are: cards with a search box and an All / Drafts / Approved filter,
then the open instruction beside the list.

- **New instruction** takes a name, a description, and the Markdown of the
  block, then opens the draft.
- The open instruction shows its lifecycle and its next action, its text and
  description with the scan in **Text**, and in **Assignments** a tree whose
  root is the organisation, with a switch per node. At the organisation, a Lock
  button locks the name. A refusal is shown as the API answers it; a lock reads
  "Locked: no project, repository, or agent may replace this block."

The organisation's home and the project's settings show what a node's tasks
receive: one line per block in the order of delivery, with *Inherited from…*,
*Defined here*, *Replaces the one of…*, and *Locked*, and a gauge of the
preamble's size against the limit. The project's settings choose the node: the
project, one of its repositories, or one of its agents. An agent's view leaves
out repositories, whose blocks depend on the task.
