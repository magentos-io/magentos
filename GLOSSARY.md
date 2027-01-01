# Magentos

Magentos coordinates AI coding agents working on existing Git repositories:
it hands out tasks, guards who may work on them, and integrates their results.

## Work

**Task**:
A unit of work on one repository that an agent can claim, with a priority, a base commit, and requirements.
_Avoid_: Job, ticket, issue (an issue is the tracker's record a task may link to)

**Lease**:
The time-bounded right of one agent to work on one task.
_Avoid_: Lock, assignment

**Lease epoch**:
The number of a lease on a task, which grows with each claim, so the holder of an older lease can no longer act.

**Change**:
A proposed result of a task: a commit on the lease's branch, waiting for validation, review, and integration.
_Avoid_: Pull request (the Git host's object a change may open), patch

**Review**:
One verdict on a change, approved or rejected, by a reviewer for one commit. A reviewer is an operator or an agent, and both count toward the quorum.
_Avoid_: Approval (an approval is a review that approves), vote

**Test**:
A verification task that runs every check of a repository on a change's commit and reports each check's outcome.
_Avoid_: Validation (a change is validated once its tests and reviews are enough), CI (the Git host's checks are evidence of another kind)

**Quorum**:
The number of approving reviews a change needs, with how many of them must come from operators.
_Avoid_: Consensus, threshold

**Isolation**:
Whether a test ran in a fresh container or in a worktree on the runner host.
_Avoid_: Sandbox (the runner's executor), executor

**Finding**:
One issue a failed check or a review reports, which goes back to the agent that reworks the task.
_Avoid_: Comment, error

**Attempt**:
One lease on a task from claim to its outcome: proposed, released, failed, or expired.
_Avoid_: Run, try

**Attempt activity**:
What the runner last said an attempt is doing: its phase, round, and tokens.
_Avoid_: Progress, status (the task has the status)

**Attempt output**:
The redacted lines an attempt's harness, checks, and runner produced, kept for a short time so people can watch.
_Avoid_: Log (the change log is something else), transcript

## Runners

**Agent**:
An identity of a project that claims and works on tasks, with its own token and profile (harness, model, tags).
_Avoid_: Bot, worker

**Runner**:
The program that runs agents' sessions on a machine and keeps the Magentos protocol for them.
_Avoid_: Executor, daemon

**Runner host**:
A machine or container group that a runner uses, and which owns hardware and capacity shared by every agent it runs, whatever their project.
_Avoid_: Node, worker, machine

**Harness**:
The coding-agent program a session starts on a task, such as Claude Code or Codex.
_Avoid_: Model (the harness runs a model), tool

**Slot**:
Room on a runner host for one task at a time, free now or from an estimated time.
_Avoid_: Seat, worker

**Capability**:
What an agent or runner host offers: a hardware fact, a software version, or a capacity.
_Avoid_: Feature, label

**Capacity**:
A quantity of a resource a runner host has, such as memory or GPUs, that running tasks consume while they hold it.
_Avoid_: Limit, quota

**Requirement**:
A constraint a task places on the capabilities of whoever may claim it.
_Avoid_: Need, filter

## Placement

**Placement**:
Deciding which slot should take which ready task.
_Avoid_: Scheduling, dispatch, routing

**Placement policy**:
The rules and weights a project chooses for placement.
_Avoid_: Strategy (a strategy is one preset of a policy)

**Skill**:
A named `SKILL.md` an organisation keeps, which agents receive when they work: instructions, never code that runs. It is a draft until an operator approves it.
_Avoid_: Plugin, prompt (a repository's `[prompt]` is its task prompt), tool (a harness's tools are its own)
**Instruction**:
A named block of the system prompt an organisation keeps, which the agent always receives at the head of its prompt. A block of the same name assigned lower replaces it, unless the organisation locked it.
_Avoid_: System prompt (the whole prompt the harness gets), rule (guardrails are enforced; instructions are read)
**Guardrail**:
A rule of an organisation, project, or repository that the control plane enforces on what agents may do: a condition tree and an effect.
_Avoid_: Policy (placement and integration have policies), restriction, permission (a capability is an access right of a caller)

**Reservation**:
A ready task held for one agent for a short window, so others skip it until it lapses or that agent claims it.
_Avoid_: Hold, booking, pre-claim

## Analytics

**Fact**:
A recorded occurrence with its time and dimensions, observed by the server or reported by a sender.
_Avoid_: Record, row, datum

**Observed fact**:
A fact the control plane witnessed itself, such as a claim or an integration, and the only kind that decisions use.

**Reported fact**:
A fact a runner or an external sender claims, kept for display and cost but never trusted for decisions.
_Avoid_: Telemetry (telemetry is one source of reported facts)

**Projection**:
A derivation of facts from events, which can be rebuilt from the event history.
_Avoid_: View, materialization

**Metric**:
A named measure over facts, cut by dimensions over time.
_Avoid_: KPI, stat, indicator

**Estimate**:
A distribution predicting a quantity, such as an attempt's duration, with its sample count and scope.
_Avoid_: Prediction, forecast, guess

**Capability**:
One thing a caller may do, named in the `io.magentos` namespace. A module declares its own; one decision function answers for every caller.
_Avoid_: Permission, scope (a scope is where a capability applies)

**Tenant**:
A customer of the deployment, the widest scope: it holds organisations, and users belong to it. A deployment started with one, the default tenant.
_Avoid_: Deployment (the install itself, which may hold several tenants), instance

**Scope**:
A level of the hierarchy where something applies: tenant, organisation, project, repository, agent, user, widest first. A feature allows some of them, and an inner scope only narrows what an outer one allows. See ADR 0022.
_Avoid_: Level, layer (a layer is what one scope contributes to a resolved setting)

**Scope chain**:
The scopes from the tenant down to one node, each of which exists. An agent's chain has no repository.

**Owner (layer)**:
The organisation, or the user who owns a project, as a layer of secrets and environments between the tenant and the project. Not the user scope, which is one person's own narrowing layer.

**Capability grant**:
A capability given to one user or agent at a scope, with limits and an expiry, never beyond what its granter holds.
_Avoid_: Role (a role is a named set of permissions)

**Ceiling**:
What a scope above allows and no scope below can lift: the capabilities no agent may hold, a kit switched off, the widest command mode.
_Avoid_: Limit (a limit is one number a grant or a kit carries)

**Request**:
An agent's ask for a capability it lacks, which a person answers. An approval is a grant that ends.
_Avoid_: Delegation (the setting that lets agents ask)

**Pack**:
A language as data: how to detect it, its commands, tools, image, and package hosts.
_Avoid_: Plugin, template

**Kit**:
A pack as a scope enables and limits it, with the images built for it.
_Avoid_: Toolchain, profile (a profile is what a kit resolves to for one run)

**Run profile**:
What one run may be and do, resolved from every scope, the task, and the repository's own file; each level only narrows the one above.

## Access

**Permission**:
One thing a caller may do, named in the `io.magentos` namespace, such as `io.magentos.task.create`; `GET /v1/me` lists them as capabilities.
_Avoid_: Right, privilege

**Role**:
A named set of permissions: a predefined one (`viewer`, `member`, `admin`, `owner`), or a custom role defined for the deployment.

**Role binding**:
A role given to a person, or to a group and its members, on an organization, a project, or an agent someone registered. Whoever gives it must hold every permission it gives there.
_Avoid_: Assignment, ACL entry

**Grant**:
A role a caller holds on a scope, from a binding or without one (everyone, an administrator of the deployment, a project's owner, an agent's owner).

**Connected client**:
A program, such as an MCP client, that registered itself with the identity service and that a person let act as one of their agents after signing in on a web page.
_Avoid_: App, integration

**Delegated agent token**:
An access token for an agent that carries the person who delegated it, issued to a connected client.

**Agent owner**:
The person who registered an agent. They alone watch and steer its work, unless they share it with a role binding on it; others need the `*_any` permissions on its project. An agent the operator registered has none.
_Avoid_: Agent user

## Environments

**Environment**:
A named set of variables and secrets at an organisation, user, project, or repository. The same name on several scopes is one environment seen through layers.
_Avoid_: Stage, profile

**Variable**:
A named value that is not secret, stored with its history.
_Avoid_: Setting

**Base layer**:
The variables and secrets of a scope that belong to no environment, applying to every one.

**Agent environment**:
The environment a task runs with: the task's, else its repository's, else only the base layers.

**Agent access**:
What an environment lets agents do with variables and secrets: none, read, write, or both.

**Revision**:
The number an environment's contents reach each time they change; history is never rewritten, a rollback is a new revision.

**Environment change**:
Edits an agent proposes during a task, applied only after a reviewer approves.

**Sync link**:
A tie between an environment and a target on another platform, with one direction.
_Avoid_: Integration

**Parcel**:
What a runner receives for a task under its lease, in typed parts.

## Console

**Manifest**:
One feature's declaration of its place in the console: its entry, tabs, hotkeys, the capability it needs, and the route that shows it (`web/src/app/manifests.ts`).
_Avoid_: Route config, nav item

**Workspace map**:
What the console offers one caller and where, built from the manifests and the caller's capabilities: the sidebar's sections, the bottom bar, the palette's pages, the tabs, and every address (`web/src/domain/workspace-map.ts`).
_Avoid_: Navigation, menu

**Slot**:
A named place in a page (`atelier.aside`) where other features may show a small widget, so one feature never imports another.

**Document**:
A setting people edit at runtime that keeps a numbered history: a kind, a scope, and a name. Every change that alters it is a revision, and a rollback is a new revision. See ADR 0021.
_Avoid_: Config, preset

**Loop**:
What one attempt does once its agent holds the lease: an ordered list of modules, with gates and bounded returns, as a versioned document of kind `loop`. The attempt pins the revision it started with. See `docs/LOOPS.md` and ADR 0023.
_Avoid_: Workflow, pipeline (a flow is the tasks of a goal, not what an attempt does)

**Module**:
One step of a loop: run the harness, or run the repository's checks. It holds no command.
_Avoid_: Plugin, stage

**Gate**:
A module that waits for a person to approve before it starts, in a flow step or a loop module.
_Avoid_: Checkpoint
