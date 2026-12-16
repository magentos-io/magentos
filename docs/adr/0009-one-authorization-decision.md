# One authorization decision, from roles held on scopes

What a person may do is decided in one place: the grants they hold (a role on
the deployment, an organization, or a project) checked against the permission
each route names (`docs/AUTHORIZATION.md`). Roles are sets of the permissions
`GET /v1/me` already listed; bindings live in the control plane's database;
the decision is a pure function in `magentos-domain`. Whoever gives a role
must hold every permission it gives where they give it, except the
deployment's administrators, who are how a permission no one holds is given.

Before, a person's access was spread over a list of routes members could call,
an administrator flag, ownership checks written in two handlers, owner filters
in two queries, and a table in `GET /v1/me` that mirrored them by hand. Each
new rule, such as private agents or shared conversations, would have added one
more place. Roles held on scopes give predefined roles, custom roles, and
grants on one resource with the same mechanism: a binding.

Bindings stay in the control plane rather than the identity service, which
its roadmap had suggested: the scopes they name (organizations, projects, and
soon agents and conversations) live there, a decision needs no call and no
token claim, and a change applies to the next request instead of the next
token. The identity service still says who is an administrator of the
deployment.

The cost: a person's request reads their grants from the database, which
`GET /v1/me` and the middleware share; agents keep a fixed list of routes,
outside roles, so that no binding can widen what an untrusted runner does; and
until routes check their resource, a role on an organization or a project
reaches only the routes that do.
