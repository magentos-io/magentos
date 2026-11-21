//! The catalog as a tree: organisations with their groups, connections, and
//! projects; projects with their repositories, agents, and connections; and
//! users with what they own.

use std::collections::HashMap;

use magentos_contracts::{
    AgentResponse, ConnectionId, ConnectionOwner, ConnectionResponse, GroupId, GroupResponse,
    OrganizationId, OrganizationResponse, ProjectId, ProjectOwner, ProjectResponse, RepositoryId,
    RepositoryResponse, ResourceKind, UserId, UserResponse,
};
use uuid::Uuid;

/// Everything the tree is made of.
#[derive(Debug, Default)]
pub struct Catalog {
    pub organizations: Vec<OrganizationResponse>,
    pub users: Vec<UserResponse>,
    pub groups: Vec<GroupResponse>,
    pub projects: Vec<ProjectResponse>,
    pub repositories: Vec<RepositoryResponse>,
    pub connections: Vec<ConnectionResponse>,
}

/// One row of the tree.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Node {
    Organization(OrganizationId),
    User(UserId),
    Group(GroupId),
    Project(ProjectId),
    Repository(RepositoryId),
    Connection(ConnectionId),
    /// The agents of a project, as one row.
    Agents(ProjectId),
}

impl Node {
    /// The resource the row stands for; `None` for a summary row.
    pub fn resource(self) -> Option<(ResourceKind, Uuid)> {
        Some(match self {
            Self::Organization(id) => (ResourceKind::Organization, id.0),
            Self::User(id) => (ResourceKind::User, id.0),
            Self::Group(id) => (ResourceKind::Group, id.0),
            Self::Project(id) => (ResourceKind::Project, id.0),
            Self::Repository(id) => (ResourceKind::Repository, id.0),
            Self::Connection(id) => (ResourceKind::Connection, id.0),
            Self::Agents(_) => return None,
        })
    }
}

/// A row as shown: its node, how deep it sits, and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub node: Node,
    pub depth: usize,
    pub name: String,
    pub detail: String,
}

impl Catalog {
    /// The rows, depth first: organisations, then users.
    pub fn rows(&self, agents: &[AgentResponse]) -> Vec<Row> {
        let mut agent_counts: HashMap<ProjectId, usize> = HashMap::new();
        for agent in agents {
            *agent_counts.entry(agent.project_id).or_default() += 1;
        }
        let mut rows = Vec::new();
        for organization in &self.organizations {
            rows.push(Row {
                node: Node::Organization(organization.id),
                depth: 0,
                name: organization.name.clone(),
                detail: "organisation".to_owned(),
            });
            self.groups_under(organization.id, None, 1, &mut rows);
            self.connections_of(
                &ConnectionOwner::Organization(organization.id),
                1,
                &mut rows,
            );
            let owner = ProjectOwner::Organization(organization.id);
            self.projects_of(&owner, &agent_counts, &mut rows);
        }
        for user in &self.users {
            rows.push(Row {
                node: Node::User(user.id),
                depth: 0,
                name: user.name.clone(),
                detail: "user".to_owned(),
            });
            self.connections_of(&ConnectionOwner::User(user.id), 1, &mut rows);
            self.projects_of(&ProjectOwner::User(user.id), &agent_counts, &mut rows);
        }
        rows
    }

    fn groups_under(
        &self,
        organization: OrganizationId,
        parent: Option<GroupId>,
        depth: usize,
        rows: &mut Vec<Row>,
    ) {
        for group in self.groups.iter().filter(|group| {
            group.organization_id == organization && group.parent_group_id == parent
        }) {
            rows.push(Row {
                node: Node::Group(group.id),
                depth,
                name: group.name.clone(),
                detail: "group".to_owned(),
            });
            self.groups_under(organization, Some(group.id), depth + 1, rows);
        }
    }

    fn connections_of(&self, owner: &ConnectionOwner, depth: usize, rows: &mut Vec<Row>) {
        for connection in self
            .connections
            .iter()
            .filter(|connection| &connection.owner == owner)
        {
            rows.push(Row {
                node: Node::Connection(connection.id),
                depth,
                name: connection.name.clone(),
                detail: format!(
                    "connection · {} · {}",
                    connection.provider.as_str(),
                    connection.status
                ),
            });
        }
    }

    fn projects_of(
        &self,
        owner: &ProjectOwner,
        agent_counts: &HashMap<ProjectId, usize>,
        rows: &mut Vec<Row>,
    ) {
        for project in self
            .projects
            .iter()
            .filter(|project| project.owner.as_ref() == Some(owner))
        {
            rows.push(Row {
                node: Node::Project(project.id),
                depth: 1,
                name: project.name.clone(),
                detail: format!("project · lease {}s", project.max_lease_seconds),
            });
            for repository in self
                .repositories
                .iter()
                .filter(|repository| repository.project_id == project.id)
            {
                let connection = repository
                    .connection_id
                    .and_then(|id| self.connection(id))
                    .map(|connection| format!(" · via {}", connection.name))
                    .unwrap_or_default();
                rows.push(Row {
                    node: Node::Repository(repository.id),
                    depth: 2,
                    name: repository.name.clone(),
                    detail: format!(
                        "{} · {} approval{} · {}{connection}",
                        branch(&repository.default_ref),
                        repository.required_approvals,
                        if repository.required_approvals == 1 {
                            ""
                        } else {
                            "s"
                        },
                        repository.merge_method
                    ),
                });
            }
            if let Some(count) = agent_counts.get(&project.id) {
                rows.push(Row {
                    node: Node::Agents(project.id),
                    depth: 2,
                    name: "agents".to_owned(),
                    detail: count.to_string(),
                });
            }
            self.connections_of(&ConnectionOwner::Project(project.id), 2, rows);
        }
    }

    pub fn organization(&self, id: OrganizationId) -> Option<&OrganizationResponse> {
        self.organizations.iter().find(|item| item.id == id)
    }

    pub fn user(&self, id: UserId) -> Option<&UserResponse> {
        self.users.iter().find(|item| item.id == id)
    }

    pub fn group(&self, id: GroupId) -> Option<&GroupResponse> {
        self.groups.iter().find(|item| item.id == id)
    }

    pub fn project(&self, id: ProjectId) -> Option<&ProjectResponse> {
        self.projects.iter().find(|item| item.id == id)
    }

    pub fn repository(&self, id: RepositoryId) -> Option<&RepositoryResponse> {
        self.repositories.iter().find(|item| item.id == id)
    }

    pub fn connection(&self, id: ConnectionId) -> Option<&ConnectionResponse> {
        self.connections.iter().find(|item| item.id == id)
    }

    /// The name a row shows for `node`.
    pub fn name(&self, node: Node) -> Option<&str> {
        Some(match node {
            Node::Organization(id) => &self.organization(id)?.name,
            Node::User(id) => &self.user(id)?.name,
            Node::Group(id) => &self.group(id)?.name,
            Node::Project(id) => &self.project(id)?.name,
            Node::Repository(id) => &self.repository(id)?.name,
            Node::Connection(id) => &self.connection(id)?.name,
            Node::Agents(_) => "agents",
        })
    }

    /// Where a move may take `node`, found by name or ID prefix: a group
    /// of the same organisation or `top`, an organisation or a user, or a
    /// project.
    pub fn destination(&self, node: Node, wanted: &str) -> Result<Destination, String> {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return Err("name where it goes".to_owned());
        }
        match node {
            Node::Group(id) => {
                if wanted == "top" {
                    return Ok(Destination::Group(None));
                }
                let organization = self.group(id).map(|group| group.organization_id);
                let groups = self
                    .groups
                    .iter()
                    .filter(|group| Some(group.organization_id) == organization)
                    .map(|group| (group.id.0, group.name.as_str(), group.id));
                one(groups, wanted, "group of its organisation")
                    .map(|id| Destination::Group(Some(id)))
            }
            Node::Project(_) => {
                let (kind, name) = match wanted.split_once(' ') {
                    Some(("org" | "organisation" | "organization", name)) => (Some(true), name),
                    Some(("user", name)) => (Some(false), name),
                    _ => (None, wanted),
                };
                let organizations = self
                    .organizations
                    .iter()
                    .filter(|_| kind != Some(false))
                    .map(|organization| {
                        (
                            organization.id.0,
                            organization.name.as_str(),
                            ProjectOwner::Organization(organization.id),
                        )
                    });
                let users = self
                    .users
                    .iter()
                    .filter(|_| kind != Some(true))
                    .map(|user| (user.id.0, user.name.as_str(), ProjectOwner::User(user.id)));
                one(
                    organizations.chain(users),
                    name.trim(),
                    "organisation or user; prefix org or user to tell them apart",
                )
                .map(Destination::Owner)
            }
            Node::Repository(_) => {
                let projects = self
                    .projects
                    .iter()
                    .map(|project| (project.id.0, project.name.as_str(), project.id));
                one(projects, wanted, "project").map(Destination::Project)
            }
            Node::Organization(_) | Node::User(_) | Node::Connection(_) | Node::Agents(_) => {
                Err("only groups, projects, and repositories move".to_owned())
            }
        }
    }

    /// The organisation, user, or project named `wanted` or whose ID starts
    /// with it, to own a connection; `org`, `user`, or `project` before the
    /// name tells them apart.
    pub fn owner(&self, wanted: &str) -> Result<ConnectionOwner, String> {
        let (kind, name) = match wanted.split_once(' ') {
            Some(("org" | "organisation" | "organization", name)) => (Some("org"), name),
            Some((kind @ ("user" | "project"), name)) => (Some(kind), name),
            _ => (None, wanted),
        };
        let wants = |candidate: &str| kind.is_none_or(|kind| kind == candidate);
        let organizations =
            self.organizations
                .iter()
                .filter(|_| wants("org"))
                .map(|organization| {
                    (
                        organization.id.0,
                        organization.name.as_str(),
                        ConnectionOwner::Organization(organization.id),
                    )
                });
        let users = self.users.iter().filter(|_| wants("user")).map(|user| {
            (
                user.id.0,
                user.name.as_str(),
                ConnectionOwner::User(user.id),
            )
        });
        let projects = self
            .projects
            .iter()
            .filter(|_| wants("project"))
            .map(|project| {
                (
                    project.id.0,
                    project.name.as_str(),
                    ConnectionOwner::Project(project.id),
                )
            });
        one(
            organizations.chain(users).chain(projects),
            name.trim(),
            "organisation, user, or project; prefix org, user, or project to tell them apart",
        )
    }

    /// The connections, by name.
    pub fn connections_by_name(&self) -> Vec<&ConnectionResponse> {
        let mut connections: Vec<_> = self.connections.iter().collect();
        connections.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.0.cmp(&b.id.0)));
        connections
    }

    /// How an owner reads: its kind and name, or its short ID until read.
    pub fn owner_name(&self, owner: &ConnectionOwner) -> String {
        let (kind, name, id) = match owner {
            ConnectionOwner::Organization(id) => (
                "org",
                self.organization(*id).map(|found| found.name.as_str()),
                id.0,
            ),
            ConnectionOwner::User(id) => (
                "user",
                self.user(*id).map(|found| found.name.as_str()),
                id.0,
            ),
            ConnectionOwner::Project(id) => (
                "project",
                self.project(*id).map(|found| found.name.as_str()),
                id.0,
            ),
        };
        let name = name.map_or_else(|| id.to_string()[..8].to_owned(), str::to_owned);
        format!("{kind} {name}")
    }

    /// The repositories that read through connection `id`.
    pub fn repositories_via(&self, id: ConnectionId) -> Vec<&RepositoryResponse> {
        self.repositories
            .iter()
            .filter(|repository| repository.connection_id == Some(id))
            .collect()
    }
}

/// Where a move takes a node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    /// Under this group, or to the top of the organisation.
    Group(Option<GroupId>),
    /// To this owner.
    Owner(ProjectOwner),
    /// Into this project.
    Project(ProjectId),
}

/// The one candidate named `wanted` or whose ID starts with it.
fn one<'a, T>(
    candidates: impl Iterator<Item = (Uuid, &'a str, T)>,
    wanted: &str,
    what: &str,
) -> Result<T, String> {
    let mut found: Vec<T> = Vec::new();
    let mut named: Vec<T> = Vec::new();
    for (id, name, item) in candidates {
        if name == wanted {
            named.push(item);
        } else if wanted.len() >= 4 && id.to_string().starts_with(wanted) {
            found.push(item);
        }
    }
    let mut matches = if named.is_empty() { found } else { named };
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(format!("no {what} is named {wanted:?}")),
        count => Err(format!(
            "{count} match {wanted:?}; give an ID prefix instead"
        )),
    }
}

/// A ref as its branch name.
pub fn branch(git_ref: &str) -> &str {
    git_ref.strip_prefix("refs/heads/").unwrap_or(git_ref)
}

#[cfg(test)]
mod tests {
    use magentos_contracts::ProjectOwner;

    use super::{Destination, Node};
    use crate::core::fixtures::{catalog, project_agent};

    #[test]
    fn organisations_hold_their_groups_connections_and_projects_and_users_follow() {
        let catalog = catalog();
        let app = catalog.projects[0].id;

        let rows = catalog.rows(&[project_agent(app), project_agent(app)]);

        let shown: Vec<(usize, &str, &str)> = rows
            .iter()
            .map(|row| (row.depth, row.name.as_str(), row.detail.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (0, "acme", "organisation"),
                (1, "platform", "group"),
                (2, "web", "group"),
                (1, "github-acme", "connection · github · active"),
                (1, "app", "project · lease 300s"),
                (2, "web", "main · 1 approval · merge · via github-acme"),
                (2, "agents", "2"),
                (0, "alice", "user"),
            ]
        );
    }

    #[test]
    fn a_move_finds_its_destination_by_name_or_id_prefix() {
        let catalog = catalog();
        let web = Node::Group(catalog.groups[1].id);
        let platform = Node::Group(catalog.groups[0].id);
        let project = Node::Project(catalog.projects[0].id);
        let repository = Node::Repository(catalog.repositories[0].id);

        assert_eq!(
            catalog.destination(web, "top"),
            Ok(Destination::Group(None))
        );
        assert_eq!(
            catalog.destination(platform, "web"),
            Ok(Destination::Group(Some(catalog.groups[1].id)))
        );
        assert_eq!(
            catalog.destination(project, "user alice"),
            Ok(Destination::Owner(ProjectOwner::User(catalog.users[0].id)))
        );
        assert_eq!(
            catalog.destination(repository, "00000000-0000-0000-0000-000000000003"),
            Ok(Destination::Project(catalog.projects[0].id))
        );
        assert!(catalog.destination(project, "nobody").is_err());
        assert!(
            catalog
                .destination(Node::Organization(catalog.organizations[0].id), "x")
                .is_err()
        );
    }
}
