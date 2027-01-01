//! Agents, their API tokens, and the principals that act through the API.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    AgentId, AgentTokenId, ConnectedSessionId, Mrn, ProjectId, RunnerHostId, UserId,
    ValidationError,
};

/// Every agent token starts with this marker.
pub const AGENT_TOKEN_MARKER: &str = "mag_";
/// Length of the public lookup prefix inside an agent token.
pub const AGENT_TOKEN_PREFIX_LENGTH: usize = 8;
/// Length of the secret part of an agent token.
pub const AGENT_TOKEN_SECRET_LENGTH: usize = 32;
/// Longest accepted agent name.
pub const MAX_AGENT_NAME_LENGTH: usize = 100;
/// Longest accepted agent `harness` or `model`.
pub const MAX_AGENT_PROFILE_LENGTH: usize = 100;

/// Kind of caller that caused a change, as recorded in the change log.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ActorKind {
    /// A person holding the operator token.
    Operator,
    /// An agent authenticated by its own token.
    Agent,
    /// The background worker.
    Worker,
    /// A person signed in through an identity provider.
    User,
}

impl ActorKind {
    /// Returns the name stored in the change log.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::Agent => "agent",
            Self::Worker => "worker",
            Self::User => "user",
        }
    }

    /// Parses a stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "operator" => Some(Self::Operator),
            "agent" => Some(Self::Agent),
            "worker" => Some(Self::Worker),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

/// An authenticated agent and the one project its token is scoped to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AgentPrincipal {
    /// The agent, which becomes the lease holder of what it claims.
    pub agent_id: AgentId,
    /// Project whose tasks the agent may read and work on.
    pub project_id: ProjectId,
}

/// Who is calling, as established by authentication rather than by the request.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Principal {
    /// A person holding the operator token. The token names no user, so the
    /// operator's changes are attributed to no one; only an identity issued
    /// by the identity service names who acts.
    Operator,
    /// An agent authenticated by its token.
    Agent(AgentPrincipal),
    /// The background worker.
    Worker,
    /// A person signed in through an identity provider.
    User(UserPrincipal),
}

/// A signed-in person, and whether they administer the deployment.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UserPrincipal {
    /// The user, recorded as the actor of what they change.
    pub user_id: UserId,
    /// An instance administrator may do what the operator token may; other
    /// users only read, until organization roles say more.
    pub admin: bool,
}

impl Principal {
    /// Kind recorded in the change log.
    pub fn actor_kind(&self) -> ActorKind {
        match self {
            Self::Operator => ActorKind::Operator,
            Self::Agent(_) => ActorKind::Agent,
            Self::Worker => ActorKind::Worker,
            Self::User(_) => ActorKind::User,
        }
    }

    /// Identifier recorded as the change log's `actor`: the agent or the
    /// user. The operator and the worker have none.
    pub fn actor_id(&self) -> Option<uuid::Uuid> {
        match self {
            Self::Agent(agent) => Some(agent.agent_id.0),
            Self::User(user) => Some(user.user_id.0),
            Self::Operator | Self::Worker => None,
        }
    }

    /// The user acting, recorded on audit events. Only a signed-in user has
    /// one: the operator token, an agent, and the worker name no user.
    pub fn acting_user(&self) -> Option<UserId> {
        match self {
            Self::User(user) => Some(user.user_id),
            Self::Operator | Self::Agent(_) | Self::Worker => None,
        }
    }

    /// Whether the caller may do what the operator may: the operator token,
    /// or a user who administers the deployment.
    pub fn administers(&self) -> bool {
        match self {
            Self::Operator => true,
            Self::User(user) => user.admin,
            Self::Agent(_) | Self::Worker => false,
        }
    }

    /// Namespace of this caller's idempotency keys.
    ///
    /// Two principals never share a namespace, so one cannot replay another's
    /// stored response.
    pub fn idempotency_namespace(&self) -> String {
        match self {
            Self::Operator => "operator".to_owned(),
            Self::Agent(agent) => format!("agent:{}", agent.agent_id.0),
            Self::Worker => "worker".to_owned(),
            Self::User(user) => format!("user:{}", user.user_id.0),
        }
    }
}

/// Returns the lookup prefix of a well-formed agent token, or `None`.
///
/// A token is `mag_<8 base62 characters>_<32 base62 characters>`. Only the
/// format is checked here; the server compares the secret by hash.
pub fn agent_token_prefix(token: &str) -> Option<&str> {
    let rest = token.strip_prefix(AGENT_TOKEN_MARKER)?;
    let (prefix, secret) = rest.split_once('_')?;
    let base62 = |part: &str, length: usize| {
        part.len() == length && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    (base62(prefix, AGENT_TOKEN_PREFIX_LENGTH) && base62(secret, AGENT_TOKEN_SECRET_LENGTH))
        .then_some(prefix)
}

/// Request for registering an agent in a project.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAgentRequest {
    /// Display name, unique within the project, such as `claude-code-1`.
    pub name: String,
    /// Program that drives the model, such as `codex-cli` or `opencode`.
    /// A declaration for reporting, never used to authorize anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// Model the harness runs, such as `qwen3-coder-30b`. A declaration for
    /// reporting, never used to authorize anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What the agent does in a flow, such as `planner`. `developer` when
    /// absent. Which tasks and capabilities a duty has is the duty matrix's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
}

/// Request for changing an agent's profile. An absent field is left as it is
/// and `null` clears it; at least one field must be present.
///
/// Only the operator may send it: an agent cannot rewrite what it is reported
/// to run on. Leases and changes keep the profile they were created under.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateAgentRequest {
    /// New harness, or `null` to clear it.
    #[serde(
        default,
        deserialize_with = "present_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub harness: Option<Option<String>>,
    /// New model, or `null` to clear it.
    #[serde(
        default,
        deserialize_with = "present_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<Option<String>>,
    /// New duty. Only a person with `io.magentos.document.manage` where the
    /// agent works changes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
}

/// Tells an absent field (`None`) from an explicit `null` (`Some(None)`).
fn present_or_null<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// Validates an agent name: 1 to 100 characters, not blank, no control characters.
pub fn validate_agent_name(name: &str) -> Result<(), ValidationError> {
    if name.trim().is_empty()
        || name.chars().count() > MAX_AGENT_NAME_LENGTH
        || name.chars().any(char::is_control)
    {
        return Err(ValidationError::InvalidAgentName);
    }
    Ok(())
}

/// Validates an agent's `harness` or `model`: 1 to 100 characters, not blank, no
/// control characters. `field` names it in the error.
pub fn validate_agent_profile_field(
    field: &'static str,
    value: &str,
) -> Result<(), ValidationError> {
    if value.trim().is_empty()
        || value.chars().count() > MAX_AGENT_PROFILE_LENGTH
        || value.chars().any(char::is_control)
    {
        return Err(ValidationError::InvalidAgentProfile(field));
    }
    Ok(())
}

/// Validates a new agent: its name and, when present, its profile.
pub fn validate_create_agent(request: &CreateAgentRequest) -> Result<(), ValidationError> {
    validate_agent_name(&request.name)?;
    if let Some(harness) = &request.harness {
        validate_agent_profile_field("harness", harness)?;
    }
    if let Some(model) = &request.model {
        validate_agent_profile_field("model", model)?;
    }
    if let Some(duty) = &request.duty {
        crate::validate_duty(duty)?;
    }
    Ok(())
}

/// Validates a profile update: something must change, and what is set must be valid.
pub fn validate_update_agent(request: &UpdateAgentRequest) -> Result<(), ValidationError> {
    if request.harness.is_none() && request.model.is_none() && request.duty.is_none() {
        return Err(ValidationError::Required("harness, model, or duty"));
    }
    if let Some(duty) = &request.duty {
        crate::validate_duty(duty)?;
    }
    if let Some(Some(harness)) = &request.harness {
        validate_agent_profile_field("harness", harness)?;
    }
    if let Some(Some(model)) = &request.model {
        validate_agent_profile_field("model", model)?;
    }
    Ok(())
}

/// A registered agent.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AgentResponse {
    /// Stable agent identifier, recorded as the holder of its leases.
    pub id: AgentId,
    /// Public resource name of the agent.
    pub mrn: Mrn,
    /// Project the agent works in.
    pub project_id: ProjectId,
    /// Display name.
    pub name: String,
    /// Declared harness, if the operator recorded one.
    #[serde(default)]
    pub harness: Option<String>,
    /// Declared model, if the operator recorded one.
    #[serde(default)]
    pub model: Option<String>,
    /// What the agent does in a flow.
    #[serde(default = "crate::default_duty")]
    pub duty: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
    /// When the agent was disabled; its tokens stop working from then on.
    pub disabled_at: Option<DateTime<Utc>>,
    /// The runner host the agent last said it runs on.
    #[serde(default)]
    pub host_id: Option<RunnerHostId>,
    /// The person who registered the agent and alone watches and steers its
    /// work; `None` when the operator registered it, and its project's
    /// members do (`docs/AUTHORIZATION.md`).
    #[serde(default)]
    pub owner_id: Option<UserId>,
}

/// Agents of one project, oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListAgentsResponse {
    /// Matching agents.
    pub agents: Vec<AgentResponse>,
}

/// Request for issuing a token to an agent.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IssueAgentTokenRequest {
    /// Lifetime in seconds, counted in database time; omit for a token that
    /// lasts until it is revoked.
    #[serde(default)]
    pub expires_in_seconds: Option<u32>,
}

/// An agent token's metadata, and the token itself exactly once.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AgentTokenResponse {
    /// Stable token identifier, used to revoke it.
    pub id: AgentTokenId,
    /// Public resource name of the token.
    pub mrn: Mrn,
    /// Agent the token authenticates.
    pub agent_id: AgentId,
    /// Public part of the token, for recognizing it in lists.
    pub prefix: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
    /// When the token stops working, if it expires.
    pub expires_at: Option<DateTime<Utc>>,
    /// When the token was revoked.
    pub revoked_at: Option<DateTime<Utc>>,
    /// The bearer token. Present only in the response that issued it: Magentos
    /// keeps a hash, and a replay of the issuing request omits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Tokens of one agent, oldest first, without their secrets.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListAgentTokensResponse {
    /// The agent's tokens.
    pub tokens: Vec<AgentTokenResponse>,
}

/// A session a connected client (an MCP client, say) holds: it acts as one of
/// the person's agents until the person ends it, the agent stops, or the
/// session expires.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ConnectedSessionResponse {
    /// Stable identifier, used to end the session.
    pub id: ConnectedSessionId,
    /// The client's registered identifier.
    pub client_id: String,
    /// The name the client gave itself when it registered: the client's own
    /// word, so show it as text.
    pub client_name: String,
    /// The agent the client acts as.
    pub agent_id: AgentId,
    /// That agent's name, when the identity service knows it.
    pub agent_name: Option<String>,
    /// When the person approved the client.
    pub created_at: DateTime<Utc>,
    /// When the client last refreshed its access token.
    pub last_used_at: DateTime<Utc>,
    /// When the session ends whatever happens.
    pub expires_at: DateTime<Utc>,
    /// When the session was ended; absent in the list, which holds live
    /// sessions only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<DateTime<Utc>>,
}

/// A person's live connected sessions, most recently used first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListConnectedSessionsResponse {
    /// The sessions.
    pub sessions: Vec<ConnectedSessionResponse>,
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{
        AgentPrincipal, CreateAgentRequest, Principal, UpdateAgentRequest, agent_token_prefix,
        validate_agent_name, validate_create_agent, validate_update_agent,
    };
    use crate::{AgentId, ProjectId};

    #[test]
    fn agent_tokens_have_a_fixed_shape() {
        let secret = "a".repeat(32);
        assert_eq!(
            agent_token_prefix(&format!("mag_Ab3dE5g7_{secret}")),
            Some("Ab3dE5g7")
        );

        for token in [
            format!("mag_Ab3dE5g_{secret}"),
            format!("mag_Ab3dE5g7_{}", "a".repeat(31)),
            format!("mag_Ab3dE5g7_{secret}x"),
            format!("mag_Ab3d-5g7_{secret}"),
            format!("gho_Ab3dE5g7_{secret}"),
            format!("mag_Ab3dE5g7{secret}"),
            String::new(),
        ] {
            assert_eq!(agent_token_prefix(&token), None, "{token}");
        }
    }

    #[test]
    fn principals_never_share_an_idempotency_namespace() {
        let agent = |id: Uuid| {
            Principal::Agent(AgentPrincipal {
                agent_id: AgentId(id),
                project_id: ProjectId(Uuid::nil()),
            })
        };
        let first = agent(Uuid::new_v4()).idempotency_namespace();
        let second = agent(Uuid::new_v4()).idempotency_namespace();
        let operator = Principal::Operator.idempotency_namespace();

        assert_ne!(first, second);
        assert_ne!(first, operator);
        assert_ne!(operator, Principal::Worker.idempotency_namespace());
    }

    #[test]
    fn no_principal_without_a_user_identity_names_an_acting_user() {
        let agent = Principal::Agent(AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: ProjectId(Uuid::nil()),
        });

        for principal in [Principal::Operator, agent, Principal::Worker] {
            assert_eq!(principal.acting_user(), None, "{principal:?}");
        }
    }

    #[test]
    fn agent_names_are_bounded_and_printable() {
        assert!(validate_agent_name("claude-code-1").is_ok());
        assert!(validate_agent_name(&"a".repeat(100)).is_ok());
        for name in ["", "   ", "a\nb", &"a".repeat(101)] {
            assert!(validate_agent_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn agent_profiles_are_bounded_and_printable() {
        let create = |harness: Option<&str>, model: Option<&str>| CreateAgentRequest {
            name: "agent".into(),
            harness: harness.map(Into::into),
            model: model.map(Into::into),
            duty: None,
        };
        assert!(validate_create_agent(&create(None, None)).is_ok());
        assert!(validate_create_agent(&create(Some("opencode"), Some("qwen3-coder-30b"))).is_ok());
        assert!(validate_create_agent(&create(Some(&"a".repeat(100)), None)).is_ok());
        for bad in ["", "  ", "a\nb", &"a".repeat(101)] {
            let error = validate_create_agent(&create(Some(bad), None)).unwrap_err();
            assert_eq!(
                error.to_string(),
                "harness must be 1 to 100 printable characters"
            );
            let error = validate_create_agent(&create(None, Some(bad))).unwrap_err();
            assert_eq!(
                error.to_string(),
                "model must be 1 to 100 printable characters"
            );
        }
    }

    #[test]
    fn an_update_tells_absent_from_null() {
        let parse = |json: &str| serde_json::from_str::<UpdateAgentRequest>(json).unwrap();

        let both = parse(r#"{"harness":"goose","model":null}"#);
        assert_eq!(both.harness, Some(Some("goose".to_owned())));
        assert_eq!(both.model, Some(None));
        assert!(validate_update_agent(&both).is_ok());

        let only_model = parse(r#"{"model":"llama-3.3-70b"}"#);
        assert_eq!(only_model.harness, None);
        assert!(validate_update_agent(&only_model).is_ok());

        // Nothing to change, a blank value, and an unknown field are all refused.
        assert!(validate_update_agent(&parse("{}")).is_err());
        assert!(validate_update_agent(&parse(r#"{"model":" "}"#)).is_err());
        assert!(serde_json::from_str::<UpdateAgentRequest>(r#"{"name":"x"}"#).is_err());

        // What is sent round-trips: absent stays absent and null stays null.
        assert_eq!(
            serde_json::to_string(&both).unwrap(),
            r#"{"harness":"goose","model":null}"#
        );
    }
}
