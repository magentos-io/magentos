//! `magentos roles`: custom roles and who holds which role where
//! (`docs/AUTHORIZATION.md`).

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{
    AgentId, CreateRoleBindingRequest, CreateRoleRequest, GroupId, ListRoleBindingsQuery,
    OrganizationId, PredefinedRole, ProjectId, RoleBindingId, RoleId, RoleRef, UpdateRoleRequest,
    UserId, validate_create_role, validate_create_role_binding, validate_update_role,
};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Role operations.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List every role, predefined then custom, with its permissions.
    List,
    /// Define a custom role for the whole deployment.
    Define(DefineArgs),
    /// Rename a custom role or change its permissions, for every binding of it.
    Edit(EditArgs),
    /// Delete a custom role no binding gives.
    Delete(RoleArgs),
    /// List who holds which role where.
    Bindings(BindingsArgs),
    /// Give a person or a group a role on an organization, a project, or an
    /// agent of your own.
    Give(GiveArgs),
    /// Take back a role.
    TakeBack(TakeBackArgs),
}

/// Arguments for defining a custom role.
#[derive(ClapArgs)]
pub(crate) struct DefineArgs {
    /// Name: lower-case letters, digits, `-` and `_`.
    #[arg(long)]
    name: String,
    /// What the role is for.
    #[arg(long, default_value = "")]
    description: String,
    /// A permission it holds, such as `io.magentos.change.review`; repeat it.
    #[arg(long = "permission", required = true)]
    permissions: Vec<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for changing a custom role.
#[derive(ClapArgs)]
pub(crate) struct EditArgs {
    /// UUID of the role.
    #[arg(long)]
    role_id: Uuid,
    /// New name.
    #[arg(long)]
    name: Option<String>,
    /// New description.
    #[arg(long)]
    description: Option<String>,
    /// A permission it holds from now on; repeat it. Replaces them all.
    #[arg(long = "permission")]
    permissions: Vec<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments naming one custom role.
#[derive(ClapArgs)]
pub(crate) struct RoleArgs {
    /// UUID of the role.
    #[arg(long)]
    role_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Filters for listing bindings.
#[derive(ClapArgs)]
pub(crate) struct BindingsArgs {
    /// Bindings to this user directly.
    #[arg(long)]
    user_id: Option<Uuid>,
    /// Bindings to this group.
    #[arg(long)]
    group_id: Option<Uuid>,
    /// Bindings on this organization.
    #[arg(long)]
    organization_id: Option<Uuid>,
    /// Bindings on this project.
    #[arg(long)]
    project_id: Option<Uuid>,
    /// Bindings on this agent.
    #[arg(long)]
    agent_id: Option<Uuid>,
    /// Bindings of this custom role.
    #[arg(long)]
    role_id: Option<Uuid>,
    /// Maximum number of bindings to return.
    #[arg(long)]
    limit: Option<u32>,
}

/// Arguments for giving a role: one subject and one scope.
#[derive(ClapArgs)]
pub(crate) struct GiveArgs {
    /// `viewer`, `member`, `admin`, `owner`, or a custom role's UUID.
    #[arg(long, value_parser = parse_role)]
    role: RoleRef,
    /// The user who holds it.
    #[arg(
        long,
        conflicts_with = "group_id",
        required_unless_present = "group_id"
    )]
    user_id: Option<Uuid>,
    /// The group whose members hold it.
    #[arg(long)]
    group_id: Option<Uuid>,
    /// The organization it applies to, with its projects.
    #[arg(long, conflicts_with_all = ["project_id", "agent_id"])]
    organization_id: Option<Uuid>,
    /// The project it applies to.
    #[arg(long, conflicts_with = "agent_id")]
    project_id: Option<Uuid>,
    /// The agent of yours it applies to, with its work.
    #[arg(long)]
    agent_id: Option<Uuid>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for taking back a role.
#[derive(ClapArgs)]
pub(crate) struct TakeBackArgs {
    /// UUID of the binding, as `magentos roles bindings` lists it.
    #[arg(long)]
    binding_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// A predefined role by name, or a custom role by UUID.
fn parse_role(value: &str) -> Result<RoleRef, String> {
    if let Some(role) = PredefinedRole::parse(value) {
        return Ok(RoleRef::Predefined(role));
    }
    Uuid::parse_str(value)
        .map(|id| RoleRef::Custom(RoleId(id)))
        .map_err(|_| "expected viewer, member, admin, owner, or a custom role's UUID".to_owned())
}

impl Command {
    /// Runs one role operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List => {
                let url = client.versioned_endpoint("roles")?;
                let response = client.http().get(url).send().await?;
                client.print_response(response).await
            }
            Self::Define(args) => {
                let request = CreateRoleRequest {
                    name: args.name,
                    description: args.description,
                    permissions: args.permissions,
                };
                validate_create_role(&request)?;
                client
                    .run_operation(Operation::DefineRole(request), args.idempotency_key)
                    .await
            }
            Self::Edit(args) => {
                let request = UpdateRoleRequest {
                    name: args.name,
                    description: args.description,
                    permissions: (!args.permissions.is_empty()).then_some(args.permissions),
                };
                validate_update_role(&request)?;
                let operation = Operation::EditRole {
                    role_id: RoleId(args.role_id),
                    request,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Delete(args) => {
                let operation = Operation::DeleteRole {
                    role_id: RoleId(args.role_id),
                    name: args.role_id.to_string(),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Bindings(args) => {
                let query = ListRoleBindingsQuery {
                    user_id: args.user_id.map(UserId),
                    group_id: args.group_id.map(GroupId),
                    organization_id: args.organization_id.map(OrganizationId),
                    project_id: args.project_id.map(ProjectId),
                    agent_id: args.agent_id.map(AgentId),
                    role_id: args.role_id.map(RoleId),
                    limit: args.limit,
                };
                let url = client.versioned_endpoint("role-bindings")?;
                let response = client.http().get(url).query(&query).send().await?;
                client.print_response(response).await
            }
            Self::Give(args) => {
                let request = CreateRoleBindingRequest {
                    role: args.role,
                    user_id: args.user_id.map(UserId),
                    group_id: args.group_id.map(GroupId),
                    organization_id: args.organization_id.map(OrganizationId),
                    project_id: args.project_id.map(ProjectId),
                    agent_id: args.agent_id.map(AgentId),
                };
                validate_create_role_binding(&request)?;
                client
                    .run_operation(Operation::GiveRole(request), args.idempotency_key)
                    .await
            }
            Self::TakeBack(args) => {
                let operation = Operation::TakeBackRole {
                    binding_id: RoleBindingId(args.binding_id),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{PredefinedRole, RoleId, RoleRef};
    use uuid::Uuid;

    use super::parse_role;

    #[test]
    fn a_role_is_named_or_identified() {
        assert_eq!(
            parse_role("member"),
            Ok(RoleRef::Predefined(PredefinedRole::Member))
        );
        let id = Uuid::new_v4();
        assert_eq!(parse_role(&id.to_string()), Ok(RoleRef::Custom(RoleId(id))));
        assert!(parse_role("root").is_err());
    }
}
