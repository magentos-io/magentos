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

Skills are in **Inventory** (`/inventory?kind=skills`). The page opens on every skill as a card (what it is for, its status, version, source, and use) with a search box and an All / Drafts / Approved filter. Opening one puts the list in a narrow column beside it; the address keeps the skill and the panel open (`&id=…&panel=…`).

- **New skill** opens the form in the same place: choose a source (write from a template, paste text, upload a `SKILL.md`, or import a folder from a repository), fill it in an editor with syntax highlighting (Markdown with YAML front matter), and create a draft. A summary beside it shows the name and description read from the front matter. It makes the same requests as `create` and `import`, approves or assigns nothing, and opens the new draft.
- An open skill shows its lifecycle, Written, Approved, Assigned, with one sentence on what is missing and the one next action: **Approve this text** for a draft whose scan blocks nothing, **Choose where it goes** for an approved skill assigned nowhere.
- **Text** holds the editor, with the lines the scan flagged shaded, and the scan. Changes wait in a bar under the editor that says saving makes a new version, a draft again.
- **Assignments** is a tree: the organization, its projects, and under each project its repositories and agents. A switch assigns the skill at that node; a repository or agent under an assigned project says which node it comes from, and the buttons above assign it to every project or remove every assignment.
- **Usage**, for an approved skill, shows how each version was delivered and how its tasks ended.
- Delete asks first.
