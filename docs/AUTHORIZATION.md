# Authorization

Who may do what in Magentos, and where. The [identity service](IDENTITY.md)
says who a token belongs to; the control plane decides what that caller may
do, from the roles they hold. This page describes that decision.

## Status

In place: permissions, predefined and custom roles, role bindings on
organizations, projects, and agents of one's own, the routes and CLI commands
that manage them, one decision behind every route, agents of one's own, and
the console's *Roles and access* screen (see [WEB.md](WEB.md)), which manages
them and shows what a person may do and why.
Coming next:

1. The routes that still need a role on the whole deployment (creating a
   task, reviewing a change, registering an agent, and so on) checking it on
   their resource instead, so that a role on a project reaches them.

## Permissions, roles, and bindings

A **permission** is one thing a caller may do, named in the `io.magentos`
namespace, such as `io.magentos.task.create`. The list is fixed in the code
(`magentos_contracts::capability`) and is what `GET /v1/me` returns as
`capabilities`.

A **role** is a named set of permissions. Magentos ships four, each holding
everything of the role before it:

| Role | Adds |
|---|---|
| `viewer` | Read tasks, changes, code, and the catalog: `task.read`, `change.read`, `code.read`, `catalog.read` |
| `member` | Watch, steer, drain, and resume the agents at work, create and tag tasks: `attempt.watch`, `attempt.steer`, `agent.stop`, `task.create`, `tag.write` |
| `admin` | See and stop other people's agents (`agent.read_any`, `agent.stop_any`), delete and requeue tasks, release any lease, review changes, manage agents, secrets, and the catalog, read the change log and the event history, retry dead letters, use the web shell: `task.delete`, `task.requeue`, `task.release_any`, `change.review`, `agent.manage`, `secret.manage`, `catalog.manage`, `log.read`, `events.export`, `delivery.manage`, `shell.use` |
| `owner` | Give and take back roles on the scope: `role.manage` |

A **custom role** is any set of the permissions people can be given, under a
name of its own, defined for the whole deployment (`POST /v1/roles`). It is
how the permissions no predefined role holds, such as `attempt.watch_any`,
are given at all. Changing its permissions changes what every binding of it
allows, at the next request. A custom role still given cannot be deleted.

A **role binding** gives a role to a person, or to a group, on a **scope**:
an organization, which covers its projects, one project, or one agent someone
registered (see [Agents of one's own](#agents-of-ones-own)). A binding to a
group reaches its members and the members of its subgroups. Bindings live in
the control plane's database (`role_bindings`), next to what they protect, so
a decision needs no network call and a change applies to the next request.

Some grants hold without a binding:

| Who | Holds |
|---|---|
| Everyone who signs in | `viewer` on the whole deployment |
| A user whose token carries `instance_role: admin` | `owner` on the whole deployment |
| The operator token | `owner` on the whole deployment |
| The owner of a project (`projects.user_id`) | `owner` on that project |
| The person who registered an agent (`agents.owner_id`) | `owner` on that agent |

Grants only add. Nothing takes a permission away, so a refusal always means
that no grant allows it, and an answer can always name the grant that gave it.

**Agents hold no role.** What an agent token may do is fixed: read and work
the tasks of its own project (`AGENT_PERMISSIONS`). Runners are untrusted, and
no binding can widen that.

## Agents of one's own

An agent belongs to the person who registered it (`owner_id` on the agent).
What it does and is told is theirs: its output, its messages, its proposals.
Their `owner` grant on the agent covers only what concerns an agent: watching
and steering its work (`attempt.watch`, `attempt.steer`) and draining or
resuming it (`agent.stop`).

A role held on the agent's project, its organization, or the whole deployment
reaches someone else's agent only through a permission of its own:

| To do this with someone else's agent | A role there needs | Held by |
|---|---|---|
| See it, in the project's agents, `GET /v1/attempts`, and `GET /v1/agent-drains` | `agent.read_any` | `admin`, `owner` |
| Drain and resume it | `agent.stop_any` | `admin`, `owner` |
| Read its output, messages, and proposals | `attempt.watch_any` | no predefined role |
| Send it messages | `attempt.steer_any` | no predefined role |

So a member of a project does not see the agents other members registered
there, and administrators, the operator included, see and stop them without
reading them. A custom role can add the last two.

The owner shares their agent with a role binding on it (`agent_id`): a role
there allows only what concerns the agent and its work, so `member` lets a
colleague watch, steer, drain, and resume it, and nothing else. Only the owner
gives roles on their agent; a role on its project or organization never does.
Roles cannot be given on an agent no one owns: its project's roles reach it.

The work on a task belongs to the agent of its latest attempt, or of the
attempt a request names (`?epoch=`): when someone owns that agent, the rules
above apply; otherwise the task's project's.

An agent registered with the operator token belongs to no one, like every
agent registered before owners existed: its work is its project's, under the
project's roles, as for any other resource there.

Deleting a person who owns agents is refused unless forced, which deletes
their agents too: handing them to their project would show their work to
people it was hidden from.

## Giving roles

Whoever holds `role.manage` on a scope gives and takes back roles there:
the `owner` of a project or organization, the owner of an agent on it, and the
deployment's administrators everywhere. Defining, changing, and deleting
custom roles needs `role.manage` on the whole deployment.

A person gives only what they hold: every permission of the role must be
allowed to them on the scope (on an agent, only the permissions that concern
it count). So giving roles never widens what the giver could do, and a project
owner cannot give `attempt.watch_any`, which they do not hold. The operator
and the deployment's administrators may give any role anywhere: it is how a
permission no one holds yet is given at all, and the change log records every
binding with who gave it.

Taking back needs `role.manage` on the binding's scope, whatever the role
allows.

## How a request is decided

1. The API authenticates the bearer and loads the caller's grants: for a
   person, their bindings (with what each custom role allows now), their
   groups' bindings, and the projects and agents they own, in one read.
2. The route policy (`crates/server/magentos-api/src/policy.rs`) names the
   permission each route needs, and how it is checked:
   - **everywhere**: the caller needs the permission on the whole
     deployment, such as `POST /v1/organizations` and `catalog.manage`;
   - **on the path's resource**: the middleware finds where the task,
     change, repository, project, organization, or agent that the path names
     sits, and checks the permission there, such as
     `DELETE /v1/tasks/{task_id}` and `task.delete`, or
     `PUT /v1/projects/{project_id}/secrets/{name}` and `secret.manage`
     (`Rule::On`, with its `Target`);
   - **per resource**: the handler finds where the resource sits and checks
     the permission there, so that a role on its project or organization is
     enough, such as `POST /v1/tasks/{task_id}/messages` and
     `attempt.steer`. It is also how a route that names its resource in the
     body is checked: `POST /v1/tasks` (the repository) and `POST
     /v1/projects` (the organization; a project a user owns belongs to
     none, so only the deployment places it);
   - **listed**: a list filtered to where the permission reaches, such as
     `GET /v1/attempts`, which answers an empty list rather than `403`.

   A route missing from the policy is refused to people, and a test fails
   until every route the router registers has a rule or is one only agents
   call.
3. The operator and the deployment's administrators may call every route.
   Agents may call only their fixed routes.
4. A refusal is `403 FORBIDDEN`. A resource that does not exist is refused
   like one the caller may not reach, unless they may act everywhere, so a
   refusal never tells whether it exists.

`GET /v1/me` applies the same rules: it lists a permission held on the whole
deployment, or one that handlers check per resource and that the caller holds
on at least one scope. The web shell and secret management are listed only
when the deployment offers them. The capability registry adds only what no
role gives (access requests, command execution, kits): a person's grants
alone decide the permissions above, so `GET /v1/me` never offers what a
route would refuse.

Some routes stay with the deployment, as they place things between
organizations or concern no project: creating organizations and groups,
moving a group, project, or repository, connections, users and their
secrets, runner hosts, the change log, events, dead letters, the
skill assignments and the guardrails. An unknown resource in an
**on the path's resource** route is refused unless the caller holds the
permission everywhere.

Connections hold credentials and have no project scope, and the API fetches
a repository's remote itself, with its connection. So `catalog.manage` on the
whole deployment is needed to name a remote or a connection: registering a
repository (`POST /v1/repositories`), changing its `git_remote_url`, `PUT
/v1/repositories/{id}/connection`, and importing a skill through a connection
(`POST /v1/organizations/{id}/skills/import`). A project's administrator
still changes the rest of its repositories, such as their approvals and merge
method.

Not covered yet: a member registering their own agent (`agent.manage` is
held by administrators), and moving a project to an organization the caller
administers.

## Adding a route

Give it a rule in `policy::rule`, or, when only agents call it, list it in
`auth::agent_may_call` and in the `agent_only` list of the policy's tests,
which fail on a route that has neither. Prefer `Rule::On` when the path names the
resource, then **per resource** when the body does: find its location in storage (`task_location`, `attempt_location`
for an agent's work, `agent_location`, `project_location`, `repository_location`,
`change_location`, `organization_location`) and call
`CallerGrants::require`; never skip the check for a caller who holds the
permission on the whole deployment, which does not reach other people's
agents. Add the permission to `policy::PER_RESOURCE`
so `GET /v1/me` offers it to whoever holds it anywhere. A list filters with
`Grants::reach`, or `Grants::agent_reach` when it lists agents or their
work. Never test `Principal::administers()` in a handler: the
operator and administrators hold `admin` on the whole deployment, which every
check already accepts.
