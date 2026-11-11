//! Organising the catalog: renaming organisations, users, groups, and
//! connections, and moving groups, projects, and repositories.
//!
//! A project or repository move first works out what the new place may not
//! use: a repository's connection, a task's tracker link, a dependency that
//! would cross projects. The same plan serves the preview and, inside the
//! move's transaction once the rows are locked, the move itself.

use magentos_contracts::{
    ConnectionId, ConnectionResponse, Detachment, GroupId, GroupResponse, MoveGroupRequest,
    MoveProjectRequest, MoveReport, MoveRepositoryRequest, OrganizationId, OrganizationResponse,
    ProjectId, ProjectOwner, RenameRequest, RepositoryId, ResourceKind, UserId, UserResponse,
    validate_name,
};
use sqlx::{PgConnection, Postgres, Transaction, postgres::PgRow};
use uuid::Uuid;

use crate::{
    ConnectionRow, OrganizationRow, StorageError, Store, TASK_LEASE_RESOURCE_TYPE, UserRow,
    command::{Audited, Executed, NewEvent, request_hash},
    groups::GroupRow,
};

const ORGANIZATION_RENAME_SCOPE: &str = "organizations.rename";
const USER_RENAME_SCOPE: &str = "users.rename";
const GROUP_RENAME_SCOPE: &str = "groups.rename";
const CONNECTION_RENAME_SCOPE: &str = "connections.rename";
const GROUP_MOVE_SCOPE: &str = "groups.move";
const PROJECT_MOVE_SCOPE: &str = "projects.move";
const REPOSITORY_MOVE_SCOPE: &str = "repositories.move";
/// Change states in which the worker still integrates a change.
const OPEN_CHANGE_STATES: [&str; 3] = ["proposed", "validating", "validated"];

/// One kind of resource a rename applies to.
struct Renamed<Row, Response> {
    scope: &'static str,
    aggregate: &'static str,
    event: &'static str,
    table: &'static str,
    columns: &'static str,
    missing: fn() -> StorageError,
    taken: fn() -> StorageError,
    convert: fn(Row) -> Result<Response, StorageError>,
}

impl Store {
    /// Gives an organisation a new name, unique among organisations.
    pub async fn rename_organization(
        &self,
        id: OrganizationId,
        request: RenameRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<OrganizationResponse, StorageError> {
        let kind = Renamed::<OrganizationRow, OrganizationResponse> {
            scope: ORGANIZATION_RENAME_SCOPE,
            aggregate: "organization",
            event: "io.magentos.organization.renamed.v1",
            table: "organizations",
            columns: "id, name, created_at",
            missing: || StorageError::OrganizationNotFound,
            taken: || StorageError::NameTaken,
            convert: |row| Ok(row.into()),
        };
        self.rename(kind, id.0, request, actor, idempotency_key)
            .await
    }

    /// Gives a user a new name, unique among users.
    pub async fn rename_user(
        &self,
        id: UserId,
        request: RenameRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<UserResponse, StorageError> {
        let kind = Renamed::<UserRow, UserResponse> {
            scope: USER_RENAME_SCOPE,
            aggregate: "user",
            event: "io.magentos.user.renamed.v1",
            table: "users",
            columns: "id, name, created_at",
            missing: || StorageError::UserNotFound,
            taken: || StorageError::NameTaken,
            convert: |row| Ok(row.into()),
        };
        self.rename(kind, id.0, request, actor, idempotency_key)
            .await
    }

    /// Gives a group a new name, unique among its siblings.
    pub async fn rename_group(
        &self,
        id: GroupId,
        request: RenameRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<GroupResponse, StorageError> {
        let kind = Renamed::<GroupRow, GroupResponse> {
            scope: GROUP_RENAME_SCOPE,
            aggregate: "group",
            event: "io.magentos.group.renamed.v1",
            table: "groups",
            columns: "id, organization_id, parent_group_id, name, created_at",
            missing: || StorageError::GroupNotFound,
            taken: || StorageError::GroupNameTaken,
            convert: |row| Ok(row.into()),
        };
        self.rename(kind, id.0, request, actor, idempotency_key)
            .await
    }

    /// Gives a connection a new name, unique among its owner's.
    pub async fn rename_connection(
        &self,
        id: ConnectionId,
        request: RenameRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<ConnectionResponse, StorageError> {
        let kind = Renamed::<ConnectionRow, ConnectionResponse> {
            scope: CONNECTION_RENAME_SCOPE,
            aggregate: "connection",
            event: "io.magentos.connection.renamed.v1",
            table: "connections",
            columns: "id, user_id, organization_id, project_id, provider, auth_method, name,
                      provider_config, status, created_at",
            missing: || StorageError::ConnectionNotFound,
            taken: || StorageError::NameTaken,
            convert: ConnectionResponse::try_from,
        };
        self.rename(kind, id.0, request, actor, idempotency_key)
            .await
    }

    async fn rename<Row, Response>(
        &self,
        kind: Renamed<Row, Response>,
        id: Uuid,
        request: RenameRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<Response, StorageError>
    where
        Row: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
        Response: serde::Serialize + serde::de::DeserializeOwned,
    {
        validate_name(&request.name).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(kind.scope, &(id, &request.name, actor))?;
        self.run_command(
            kind.scope,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, Row>(&format!(
                    "UPDATE {} SET name = $2 WHERE id = $1 RETURNING {}",
                    kind.table, kind.columns
                ))
                .bind(id)
                .bind(&request.name)
                .fetch_optional(&mut **transaction)
                .await
                .map_err(|error| unique_as(error, kind.taken))?
                .ok_or_else(kind.missing)?;
                let response = (kind.convert)(row)?;
                let event = NewEvent::new(
                    kind.aggregate,
                    id,
                    kind.event,
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Moves a group under another group of its organisation, or to its top
    /// level. A group cannot move under itself or one of its descendants.
    pub async fn move_group(
        &self,
        id: GroupId,
        request: MoveGroupRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<GroupResponse, StorageError> {
        let hash = request_hash(GROUP_MOVE_SCOPE, &(id, request.parent_group_id, actor))?;
        self.run_command(
            GROUP_MOVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let organization: Uuid = sqlx::query_scalar(
                    "SELECT organization_id FROM groups WHERE id = $1 FOR UPDATE",
                )
                .bind(id.0)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::GroupNotFound)?;
                if let Some(parent) = request.parent_group_id {
                    let parent_organization: Option<Uuid> =
                        sqlx::query_scalar("SELECT organization_id FROM groups WHERE id = $1")
                            .bind(parent.0)
                            .fetch_optional(&mut **transaction)
                            .await?;
                    if parent_organization != Some(organization) {
                        return Err(StorageError::GroupNotFound);
                    }
                    let under_itself: bool = sqlx::query_scalar(
                        "WITH RECURSIVE below(id) AS (
                             SELECT $1::uuid
                             UNION
                             SELECT child.id FROM groups child JOIN below
                               ON child.parent_group_id = below.id
                         )
                         SELECT EXISTS (SELECT 1 FROM below WHERE id = $2)",
                    )
                    .bind(id.0)
                    .bind(parent.0)
                    .fetch_one(&mut **transaction)
                    .await?;
                    if under_itself {
                        return Err(StorageError::GroupCycle);
                    }
                }
                let row = sqlx::query_as::<_, GroupRow>(
                    "UPDATE groups SET parent_group_id = $2 WHERE id = $1
                     RETURNING id, organization_id, parent_group_id, name, created_at",
                )
                .bind(id.0)
                .bind(request.parent_group_id.map(|parent| parent.0))
                .fetch_one(&mut **transaction)
                .await
                .map_err(|error| unique_as(error, || StorageError::GroupNameTaken))?;
                let response = GroupResponse::from(row);
                let event = NewEvent::new(
                    "group",
                    id.0,
                    "io.magentos.group.moved.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// What moving a project to `owner` would detach or be blocked by.
    pub async fn preview_project_move(
        &self,
        project: ProjectId,
        owner: &ProjectOwner,
    ) -> Result<MoveReport, StorageError> {
        let mut connection = self.pool.acquire().await?;
        project_plan(&mut connection, project, owner).await
    }

    /// Moves a project to another organisation or user, with its
    /// repositories, tasks, agents, and the connections it owns. Without
    /// `force`, it refuses while it would detach anything.
    pub async fn move_project(
        &self,
        project: ProjectId,
        request: MoveProjectRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<MoveReport, StorageError> {
        let hash = request_hash(PROJECT_MOVE_SCOPE, &(project, &request, actor))?;
        self.run_command(
            PROJECT_MOVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let locked: Option<Uuid> =
                    sqlx::query_scalar("SELECT id FROM projects WHERE id = $1 FOR UPDATE")
                        .bind(project.0)
                        .fetch_optional(&mut **transaction)
                        .await?;
                if locked.is_none() {
                    return Err(StorageError::ProjectNotFound);
                }
                let report = project_plan(transaction, project, &request.owner).await?;
                settle(&report, request.force)?;
                detach(transaction, &report).await?;
                let (organization, user) = owner_columns(&request.owner);
                sqlx::query("UPDATE projects SET organization_id = $2, user_id = $3 WHERE id = $1")
                    .bind(project.0)
                    .bind(organization)
                    .bind(user)
                    .execute(&mut **transaction)
                    .await?;
                let event = NewEvent::new(
                    "project",
                    project.0,
                    "io.magentos.project.moved.v1",
                    &Audited::new(
                        actor,
                        &serde_json::json!({
                            "project_id": project,
                            "owner": request.owner,
                            "detached": report.detached,
                        }),
                    ),
                )?;
                Ok(Executed {
                    response: report,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// What moving a repository to `project` would detach or be blocked by.
    pub async fn preview_repository_move(
        &self,
        repository: RepositoryId,
        project: ProjectId,
    ) -> Result<MoveReport, StorageError> {
        let mut connection = self.pool.acquire().await?;
        repository_plan(&mut connection, repository, project).await
    }

    /// Moves a repository, with its tasks, to another project. It cannot
    /// move while a task is leased or a change is being integrated; without
    /// `force`, it refuses while it would detach anything.
    pub async fn move_repository(
        &self,
        repository: RepositoryId,
        request: MoveRepositoryRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<MoveReport, StorageError> {
        let hash = request_hash(REPOSITORY_MOVE_SCOPE, &(repository, &request, actor))?;
        self.run_command(
            REPOSITORY_MOVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let locked: Option<Uuid> =
                    sqlx::query_scalar("SELECT id FROM repositories WHERE id = $1 FOR UPDATE")
                        .bind(repository.0)
                        .fetch_optional(&mut **transaction)
                        .await?;
                if locked.is_none() {
                    return Err(StorageError::RepositoryNotFound);
                }
                // A claim locks its task before checking the task's project,
                // so locking the tasks keeps claims out until the move ends.
                sqlx::query("SELECT id FROM tasks WHERE repository_id = $1 FOR UPDATE")
                    .bind(repository.0)
                    .execute(&mut **transaction)
                    .await?;
                let report = repository_plan(transaction, repository, request.project_id).await?;
                settle(&report, request.force)?;
                detach(transaction, &report).await?;
                sqlx::query(
                    "DELETE FROM task_dependencies dependency
                     USING tasks waiting, tasks awaited
                     WHERE waiting.id = dependency.task_id
                       AND awaited.id = dependency.depends_on_task_id
                       AND (waiting.repository_id = $1) <> (awaited.repository_id = $1)",
                )
                .bind(repository.0)
                .execute(&mut **transaction)
                .await?;
                sqlx::query("UPDATE repositories SET project_id = $2 WHERE id = $1")
                    .bind(repository.0)
                    .bind(request.project_id.0)
                    .execute(&mut **transaction)
                    .await
                    .map_err(|error| unique_as(error, || StorageError::NameTaken))?;
                let event = NewEvent::new(
                    "repository",
                    repository.0,
                    "io.magentos.repository.moved.v1",
                    &Audited::new(
                        actor,
                        &serde_json::json!({
                            "repository_id": repository,
                            "project_id": request.project_id,
                            "detached": report.detached,
                        }),
                    ),
                )?;
                Ok(Executed {
                    response: report,
                    events: vec![event],
                })
            },
        )
        .await
    }
}

/// Turns a unique violation into the conflict `taken` names.
pub(crate) fn unique_as(error: sqlx::Error, taken: fn() -> StorageError) -> StorageError {
    match &error {
        sqlx::Error::Database(database) if database.is_unique_violation() => taken(),
        _ => error.into(),
    }
}

/// Refuses a move that is blocked, or that detaches without `force`.
fn settle(report: &MoveReport, force: bool) -> Result<(), StorageError> {
    if !report.blockers.is_empty() {
        return Err(StorageError::MoveBlocked(report.blockers.join("; ")));
    }
    if !report.detached.is_empty() && !force {
        return Err(StorageError::MoveDetaches(report.detached.len()));
    }
    Ok(())
}

fn owner_columns(owner: &ProjectOwner) -> (Option<Uuid>, Option<Uuid>) {
    match owner {
        ProjectOwner::Organization(id) => (Some(id.0), None),
        ProjectOwner::User(id) => (None, Some(id.0)),
    }
}

/// Removes the connections and tracker links a plan detaches.
async fn detach(
    transaction: &mut Transaction<'_, Postgres>,
    report: &MoveReport,
) -> Result<(), StorageError> {
    let of = |kind: ResourceKind, prefix: &str| -> Vec<Uuid> {
        report
            .detached
            .iter()
            .filter(|detached| detached.resource == kind && detached.loses.starts_with(prefix))
            .map(|detached| detached.id)
            .collect()
    };
    sqlx::query("UPDATE repositories SET connection_id = NULL WHERE id = ANY($1)")
        .bind(of(ResourceKind::Repository, LOSES_CONNECTION))
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM task_external_links WHERE task_id = ANY($1)")
        .bind(of(ResourceKind::Task, LOSES_LINK))
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

const LOSES_CONNECTION: &str = "its connection";
const LOSES_LINK: &str = "its tracker link";
const LOSES_DEPENDENCY: &str = "its dependency";

/// The repositories a move takes along, and where they would land.
struct Place {
    /// Condition on `repository` selecting what moves, comparing with `$4`.
    scope: &'static str,
    scope_id: Uuid,
    /// The project they would belong to, and its owner.
    project: Uuid,
    user: Option<Uuid>,
    organization: Option<Uuid>,
}

impl Place {
    /// Runs `query`, whose `$1` to `$3` are the destination project and its
    /// owning user and organisation, and `$4` the scope.
    async fn fetch<Row>(
        &self,
        connection: &mut PgConnection,
        query: &str,
    ) -> Result<Vec<Row>, StorageError>
    where
        Row: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
    {
        Ok(sqlx::query_as(query)
            .bind(self.project)
            .bind(self.user)
            .bind(self.organization)
            .bind(self.scope_id)
            .fetch_all(connection)
            .await?)
    }
}

/// A connection is usable by a project it belongs to, or that belongs to the
/// connection's owner: `$1` to `$3` name the project and owner after the move.
const UNUSABLE: &str = "NOT COALESCE(
    connection.project_id = $1
    OR connection.user_id = $2
    OR connection.organization_id = $3, false)";

async fn project_plan(
    connection: &mut PgConnection,
    project: ProjectId,
    owner: &ProjectOwner,
) -> Result<MoveReport, StorageError> {
    let current: Option<(Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as("SELECT organization_id, user_id FROM projects WHERE id = $1")
            .bind(project.0)
            .fetch_optional(&mut *connection)
            .await?;
    let current = current.ok_or(StorageError::ProjectNotFound)?;
    let (organization, user) = owner_columns(owner);
    let exists: bool = match owner {
        ProjectOwner::Organization(id) => {
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM organizations WHERE id = $1)")
                .bind(id.0)
                .fetch_one(&mut *connection)
                .await?
        }
        ProjectOwner::User(id) => {
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
                .bind(id.0)
                .fetch_one(&mut *connection)
                .await?
        }
    };
    if !exists {
        return Err(match owner {
            ProjectOwner::Organization(_) => StorageError::OrganizationNotFound,
            ProjectOwner::User(_) => StorageError::UserNotFound,
        });
    }
    let mut report = MoveReport::default();
    if current == (organization, user) {
        report
            .blockers
            .push("the project already belongs to that owner".to_owned());
        return Ok(report);
    }
    let place = Place {
        scope: "repository.project_id = $4",
        scope_id: project.0,
        project: project.0,
        user,
        organization,
    };
    report
        .detached
        .extend(repository_connections(&mut *connection, &place).await?);
    report
        .detached
        .extend(task_links(&mut *connection, &place).await?);
    Ok(report)
}

async fn repository_plan(
    connection: &mut PgConnection,
    repository: RepositoryId,
    project: ProjectId,
) -> Result<MoveReport, StorageError> {
    let current: Option<(Uuid, String)> =
        sqlx::query_as("SELECT project_id, name FROM repositories WHERE id = $1")
            .bind(repository.0)
            .fetch_optional(&mut *connection)
            .await?;
    let (current, name) = current.ok_or(StorageError::RepositoryNotFound)?;
    let destination: Option<(String, Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as("SELECT name, user_id, organization_id FROM projects WHERE id = $1")
            .bind(project.0)
            .fetch_optional(&mut *connection)
            .await?;
    let (project_name, user, organization) = destination.ok_or(StorageError::ProjectNotFound)?;
    let mut report = MoveReport::default();
    if current == project.0 {
        report
            .blockers
            .push("the repository is already in that project".to_owned());
        return Ok(report);
    }
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM repositories WHERE project_id = $1 AND name = $2)",
    )
    .bind(project.0)
    .bind(&name)
    .fetch_one(&mut *connection)
    .await?;
    if taken {
        report.blockers.push(format!(
            "{project_name} already has a repository named {name}"
        ));
    }
    let leased: Vec<String> = sqlx::query_scalar(
        "SELECT task.title FROM leases lease JOIN tasks task ON task.id = lease.resource_id
         WHERE lease.resource_type = $1 AND task.repository_id = $2 AND lease.expires_at > now()
         ORDER BY task.created_at",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(repository.0)
    .fetch_all(&mut *connection)
    .await?;
    report.blockers.extend(
        leased
            .into_iter()
            .map(|title| format!("task {title:?} is leased; release it or let the lease lapse")),
    );
    let integrating: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT task.title FROM changes change JOIN tasks task ON task.id = change.task_id
         WHERE task.repository_id = $1 AND change.status = ANY($2)",
    )
    .bind(repository.0)
    .bind(&OPEN_CHANGE_STATES[..])
    .fetch_all(&mut *connection)
    .await?;
    report.blockers.extend(
        integrating
            .into_iter()
            .map(|title| format!("a change of task {title:?} is still being integrated")),
    );
    let place = Place {
        scope: "repository.id = $4",
        scope_id: repository.0,
        project: project.0,
        user,
        organization,
    };
    report
        .detached
        .extend(repository_connections(&mut *connection, &place).await?);
    report
        .detached
        .extend(task_links(&mut *connection, &place).await?);
    let crossing: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT waiting.id, waiting.title, awaited.title
         FROM task_dependencies dependency
         JOIN tasks waiting ON waiting.id = dependency.task_id
         JOIN tasks awaited ON awaited.id = dependency.depends_on_task_id
         WHERE (waiting.repository_id = $1) <> (awaited.repository_id = $1)
         ORDER BY waiting.created_at, awaited.created_at",
    )
    .bind(repository.0)
    .fetch_all(&mut *connection)
    .await?;
    report
        .detached
        .extend(crossing.into_iter().map(|(id, title, awaited)| Detachment {
            resource: ResourceKind::Task,
            id,
            name: title,
            loses: format!("{LOSES_DEPENDENCY} on {awaited:?}, in another project"),
        }));
    Ok(report)
}

/// Moving repositories whose connection the destination may not use.
async fn repository_connections(
    connection: &mut PgConnection,
    place: &Place,
) -> Result<Vec<Detachment>, StorageError> {
    let rows: Vec<(Uuid, String, String)> = place
        .fetch(
            connection,
            &format!(
                "SELECT repository.id, repository.name, connection.name
                 FROM repositories repository
                 JOIN connections connection ON connection.id = repository.connection_id
                 WHERE {} AND {UNUSABLE}
                 ORDER BY repository.created_at",
                place.scope
            ),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, connection)| Detachment {
            resource: ResourceKind::Repository,
            id,
            name,
            loses: format!("{LOSES_CONNECTION} {connection}"),
        })
        .collect())
}

/// Tasks of moving repositories whose tracker link goes through a connection
/// the destination may not use.
async fn task_links(
    connection: &mut PgConnection,
    place: &Place,
) -> Result<Vec<Detachment>, StorageError> {
    let rows: Vec<(Uuid, String, String)> = place
        .fetch(
            connection,
            &format!(
                "SELECT task.id, task.title, link.external_id
                 FROM task_external_links link
                 JOIN tasks task ON task.id = link.task_id
                 JOIN repositories repository ON repository.id = task.repository_id
                 JOIN connections connection ON connection.id = link.connection_id
                 WHERE {} AND {UNUSABLE}
                 ORDER BY task.created_at",
                place.scope
            ),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, title, external_id)| Detachment {
            resource: ResourceKind::Task,
            id,
            name: title,
            loses: format!("{LOSES_LINK} to {external_id}"),
        })
        .collect())
}
