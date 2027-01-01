//! What an access token says about its holder.

pub use magentos_contracts::InstanceRole;
use magentos_contracts::{MRN_PREFIX, ProjectId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The scope of the access tokens a connected client (an MCP client, say)
/// holds: the agent's, limited to what the MCP server's tools call. The API
/// refuses such a token anywhere else.
pub const MCP_SCOPE: &str = "io.magentos.mcp";

/// Who an access token was issued to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    /// A person, signed in through an identity provider. `sub` is
    /// `mrn:io.magentos:user:<uuid>`.
    User,
    /// An agent, by its key. `sub` is `mrn:io.magentos:agent:<uuid>` and
    /// [`AccessClaims::project`] names its project.
    Agent,
    /// The holder of the bootstrap operator token. `sub` is
    /// `mrn:io.magentos:operator`: the token names no person.
    Operator,
    /// A background service, by its service key. `sub` is
    /// `mrn:io.magentos:service:<key uuid>` and [`AccessClaims::scopes`] says
    /// what it may do: control-plane routes refuse it.
    Service,
}

impl TokenKind {
    /// Resource kind of `sub`.
    fn resource(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Operator => "operator",
            Self::Service => "service",
        }
    }
}

/// Who delegated the holder of an access token (RFC 8693 `act`): the person
/// who approved a connected client, as `mrn:io.magentos:user:<uuid>`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Actor {
    /// Resource name of the person.
    pub sub: String,
}

/// Claims of an access token. Unknown claims are ignored, so the identity
/// service may add one before every service reads it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AccessClaims {
    /// Issuer: the identity service's public URL.
    pub iss: String,
    /// Audience, [`ACCESS_TOKEN_AUDIENCE`](crate::ACCESS_TOKEN_AUDIENCE).
    pub aud: String,
    /// Resource name of the holder; see [`TokenKind`].
    pub sub: String,
    /// When the token was issued, in seconds since the epoch.
    pub iat: i64,
    /// When the token expires, in seconds since the epoch.
    pub exp: i64,
    /// Unique id of this token.
    pub jti: Uuid,
    /// Who the token was issued to.
    pub kind: TokenKind,
    /// The sign-in session or key the token was exchanged from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sid: Option<Uuid>,
    /// The project an agent works on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// Identity provider the user signed in through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idp: Option<Uuid>,
    /// Issued under the operator token's recovery switch, while SSO is on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recovery: bool,
    /// A user's role across the deployment; absent means member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_role: Option<InstanceRole>,
    /// The person an agent token was issued on behalf of, when a browser
    /// sign-in delegated the agent to a connected client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<Actor>,
    /// What a service may do, such as `io.magentos.analytics.read`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

impl AccessClaims {
    /// Whether the token carries scope `scope`.
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|held| held == scope)
    }
}

impl AccessClaims {
    /// The resource name `sub` holds for `kind` and `id`; the operator has no id.
    pub fn subject(kind: TokenKind, id: Option<Uuid>) -> String {
        match id {
            Some(id) => format!("{MRN_PREFIX}{}:{id}", kind.resource()),
            None => format!("{MRN_PREFIX}{}", kind.resource()),
        }
    }

    /// The holder's id: the user or the agent. `None` for the operator, or
    /// when `sub` does not match [`kind`](Self::kind).
    pub fn subject_id(&self) -> Option<Uuid> {
        let id = self
            .sub
            .strip_prefix(MRN_PREFIX)?
            .strip_prefix(self.kind.resource())?
            .strip_prefix(':')?;
        Uuid::parse_str(id).ok()
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{AccessClaims, TokenKind};

    fn claims(kind: TokenKind, sub: String) -> AccessClaims {
        AccessClaims {
            iss: "https://identity.example.com/".to_owned(),
            aud: crate::ACCESS_TOKEN_AUDIENCE.to_owned(),
            sub,
            iat: 0,
            exp: 300,
            jti: Uuid::new_v4(),
            kind,
            sid: None,
            project: None,
            idp: None,
            recovery: false,
            instance_role: None,
            act: None,
            scopes: Vec::new(),
        }
    }

    #[test]
    fn a_subject_is_the_holders_resource_name() {
        let id = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();

        assert_eq!(
            AccessClaims::subject(TokenKind::User, Some(id)),
            "mrn:io.magentos:user:00000000-0000-4000-8000-000000000001"
        );
        assert_eq!(
            AccessClaims::subject(TokenKind::Operator, None),
            "mrn:io.magentos:operator"
        );
    }

    #[test]
    fn the_subject_id_must_match_the_kind() {
        let id = Uuid::new_v4();
        let agent = AccessClaims::subject(TokenKind::Agent, Some(id));

        assert_eq!(
            claims(TokenKind::Agent, agent.clone()).subject_id(),
            Some(id)
        );
        assert_eq!(claims(TokenKind::User, agent).subject_id(), None);
        assert_eq!(
            claims(
                TokenKind::Operator,
                AccessClaims::subject(TokenKind::Operator, None)
            )
            .subject_id(),
            None
        );
        assert_eq!(
            claims(TokenKind::User, "mrn:io.magentos:user:nope".to_owned()).subject_id(),
            None
        );
    }

    #[test]
    fn optional_claims_are_left_out_and_unknown_ones_ignored() {
        let id = Uuid::new_v4();
        let written = serde_json::to_value(claims(
            TokenKind::User,
            AccessClaims::subject(TokenKind::User, Some(id)),
        ))
        .unwrap();

        for absent in ["sid", "project", "idp", "recovery"] {
            assert!(written.get(absent).is_none(), "{absent}");
        }
        let mut extended = written;
        extended["orgs"] = serde_json::json!([]);
        let read: AccessClaims = serde_json::from_value(extended).unwrap();
        assert_eq!(read.subject_id(), Some(id));
    }
}
