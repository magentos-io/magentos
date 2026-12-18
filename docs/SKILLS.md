# Skills

A skill is a `SKILL.md` an organisation keeps and agents receive when they
work: instructions in plain text, never code that Magentos runs. A block that
must always be in the prompt is an [instruction](INSTRUCTIONS.md) instead. Skills are
managed by operators, through the API, the CLI (`magentos skills`) and, for
the people who prefer it, the same calls from anywhere.

```markdown
---
name: review
description: How to review a change before proposing it.
---
# Review
Run the repository's checks first, then ...
```

The `name` is the folder an agent finds it in: lowercase letters, digits and
single hyphens. A skill is at most 64 KiB.

## Life of a skill

1. **Draft.** A skill is created from a file, or imported, and no agent
   receives it yet.
2. **Scan.** `magentos skills scan` lists what a text scan finds: a block for
   what looks like a private key or a cloud access key (a skill holds no
   secret, so it cannot be approved), and warnings for what a person should
   weigh, such as an instruction to ignore earlier ones, a download piped into a
   shell, or a link. The scan helps; it does not prove a skill safe.
3. **Approve.** `magentos skills approve` approves the skill as it reads now: it
   names the content hash it was shown, and a skill that changed since is
   refused. Any change of text is a new version and a draft again.
4. **Assign.** A skill applies to a project, a repository, or an agent of its
   organisation. Several assignments can reach a task; the same name resolves
   to one skill, the most specific winning (agent over repository over project).

## Importing

`magentos skills import --repository owner/name [--path dir] [--ref branch]`
reads `SKILL.md` through a connection to the Git host, at the commit the
branch points to now (`main` when left out), into a draft. The draft records
the repository, the path and the commit. Anything in a repository is
untrusted text that an agent would read, so an import never approves and never
assigns, and a later change upstream is not followed: import again, read it,
approve it.

Only `SKILL.md` is read; other files of a skill's folder are not imported.
Publishing a skill to a repository, and browsing a directory such as
skills.sh, are not built: import takes the repository a listing points to.

## Delivery

The agent holding a task's lease reads its skills with
`GET /v1/tasks/{id}/skills?lease_epoch=`, and the runner writes each as
`<skills_dir>/<name>/SKILL.md` in the task's worktree before the harness
starts, outside Git. The host decides whether a harness gets skills at all:
`skills_dir` in its profile (see [RUNNER.md](RUNNER.md) and
[ADR 0006](adr/0006-repositories-do-not-configure-the-host.md)). A repository
cannot widen that.

## Events and analytics

Changes to skills are events of names, versions and hashes, never of text.
`io.magentos.skill.delivered.v1` records what was handed to which task, so
[analytics](ANALYTICS.md) relates outcomes to the skills an agent was given.
"Delivered" is what is recorded: the harness does not say whether it read a
skill, and nothing here claims it did.

## In the console

Skills are in **Inventory** (`/inventory?kind=skills`), with three tabs.

- **List** shows a card per skill (what it is for, its status, version and source) with a search box and a Drafts / Approved filter.
- **Create** is one page: choose a source (write from a template, paste text, upload a `SKILL.md`, or import a folder from a repository), fill it in an editor with syntax highlighting (Markdown with YAML front matter), and create a draft. A summary beside it shows the name and description read from the front matter. The scan of the new draft follows. It makes the same requests as `create` and `import`, and approves or assigns nothing.
- **Manage** shows the skills beside the one open. The open skill has its status and why it cannot be approved yet, the text with the lines the scan flagged shaded, the scan, and where it is assigned, as a tree: the organization, its projects, and under each project its repositories and agents. A checkbox assigns the skill at that node; a repository or agent under an assigned project is marked "via its project", and the buttons above assign it to every project or remove every assignment. Delete asks first.
