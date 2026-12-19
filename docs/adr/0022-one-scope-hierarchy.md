# One scope hierarchy: tenant, organization, project, repository, agent, user

Where something applies was written ten times: `AccessScope`, a second enum for
guardrails, one each for instructions, skills, and secrets, a typed one for role
bindings, the environment layers, string labels on document layers, and five
hand-written SQL lookups of "the organisation of this project". The top level
was stored as a missing id in some tables and as the nil UUID in others, and
copies of `unwrap_or(Uuid::nil())` had to agree.

## Decision

There is one hierarchy, widest first: **tenant > organization > project >
repository > agent > user**. `magentos_contracts::Scope` is its levels and
`ScopeRef` names one node. Each feature allows a subset, declared once in
`magentos_contracts::scopes` (guardrails allow organization to repository, skills
project to agent, and so on), and a feature refuses a level outside its subset.

- **Tenant** is a real resource (`tenants`), the customer of a deployment. An
  organisation, and a user, belongs to one; a project a user owns belongs to its
  owner's tenant. Everything created before tenants belongs to the default tenant,
  whose id is fixed, and a reference to the tenant scope without an id names it.
  `deployment` and `instance`, the old names of the top level, still parse.
- **Agent** is a level of its own. An agent belongs to a project and to no
  repository, so its chain skips the repository: tenant, organization (when the
  project has one), project, agent.
- **User** is one person's own layer, below everything. It only narrows. It is not
  the owner of a project, which is a layer between the organisation and the project
  for secrets and environments; that one is named **Owner** (`SecretScope::Owner`,
  `environment::Level::Owner`).

One resolver, `magentos_storage::scope::chain_in`, turns a node into its
`ScopeChain` and checks that each node exists. A feature that folds layers asks the
chain for the ones it allows (`ScopeChain::layers`) and folds them outermost
first. Rules stay the same: an inner layer only narrows, and an enforced layer
below nothing can be lifted.

This supersedes the four scopes named in ADRs 0009, 0011, 0013 and 0021.

## Consequences

- A document, kit setting, grant, or flow run at the tenant scope stores the
  tenant's id. Old rows were rewritten by migration `0063`; the change log keeps
  the name it was written with, which readers still understand.
- Role bindings and secrets keep their column-per-scope tables (`organization_id`,
  `project_id`, `agent_id`; `user_id` for the owner) for now. A grant's scope
  (`authorization::GrantScope`) is a typed view of a level and converts to a
  `ScopeRef`.
- Tenant isolation of authorization is not yet enforced: a grant on the tenant
  still covers every resource. It needs each resource's location to carry its
  tenant, which the queries in `magentos-storage/src/authorization.rs` do not yet
  fill in.
