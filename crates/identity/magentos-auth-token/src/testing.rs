//! A stand-in identity service for tests of other services, behind the
//! `testing` feature: it signs access tokens with a key of its own, serves
//! that key to verifiers, and exchanges the credentials a test registers.

use std::{collections::HashMap, sync::Arc, sync::Mutex};

use async_trait::async_trait;
use chrono::Utc;
use jsonwebtoken::jwk::JwkSet;
use magentos_contracts::ProjectId;
use uuid::Uuid;

use crate::{
    ACCESS_TOKEN_AUDIENCE, AccessClaims, AccessTokenVerifier, Authenticator, CredentialExchange,
    ExchangeError, ExchangedToken, InstanceRole, KeySource, SigningKey, TokenKind, VerifyError,
};

/// The `iss` of a test issuer's tokens.
pub const TEST_ISSUER: &str = "http://identity.test/identity";
/// Lifetime of a test issuer's tokens.
const TTL_SECONDS: i64 = 300;

/// Who a registered credential stands for: kind, holder id, and project.
type Holder = (TokenKind, Option<Uuid>, Option<ProjectId>);

/// Signs, publishes, and exchanges like the identity service, in memory.
pub struct TestIssuer {
    key: SigningKey,
    credentials: Mutex<HashMap<String, Holder>>,
}

impl TestIssuer {
    /// A new issuer with a fresh key and no credentials.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            key: SigningKey::generate("test").expect("a fresh key always builds"),
            credentials: Mutex::default(),
        })
    }

    /// A verifier that trusts this issuer.
    pub fn verifier(self: &Arc<Self>) -> Arc<AccessTokenVerifier> {
        Arc::new(AccessTokenVerifier::with_key_source(
            TEST_ISSUER,
            self.clone(),
        ))
    }

    /// An authenticator that trusts this issuer and exchanges through it.
    pub fn authenticator(self: &Arc<Self>) -> Arc<Authenticator> {
        Arc::new(Authenticator::new(self.verifier(), self.clone()))
    }

    /// Makes `credential` exchange for operator tokens.
    pub fn accept_operator_credential(&self, credential: &str) {
        self.credentials
            .lock()
            .expect("the credentials lock is never poisoned")
            .insert(credential.to_owned(), (TokenKind::Operator, None, None));
    }

    /// Makes `credential` exchange for tokens of `agent` in `project`.
    pub fn accept_agent_credential(&self, credential: &str, agent: Uuid, project: ProjectId) {
        self.credentials
            .lock()
            .expect("the credentials lock is never poisoned")
            .insert(
                credential.to_owned(),
                (TokenKind::Agent, Some(agent), Some(project)),
            );
    }

    /// An operator access token.
    pub fn operator_token(&self) -> String {
        self.sign(TokenKind::Operator, None, None)
    }

    /// An access token of `agent`, working in `project`.
    pub fn agent_token(&self, agent: Uuid, project: ProjectId) -> String {
        self.sign(TokenKind::Agent, Some(agent), Some(project))
    }

    /// An access token of `agent` that a connected client holds: limited to
    /// the MCP server's tools, and naming `user` as the person who delegated
    /// it.
    pub fn delegated_agent_token(&self, agent: Uuid, project: ProjectId, user: Uuid) -> String {
        let now = Utc::now().timestamp();
        self.key
            .sign(&AccessClaims {
                iss: TEST_ISSUER.to_owned(),
                aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
                sub: AccessClaims::subject(TokenKind::Agent, Some(agent)),
                iat: now,
                exp: now + TTL_SECONDS,
                jti: Uuid::new_v4(),
                kind: TokenKind::Agent,
                sid: None,
                project: Some(project),
                idp: None,
                recovery: false,
                instance_role: None,
                act: Some(crate::Actor {
                    sub: AccessClaims::subject(TokenKind::User, Some(user)),
                }),
                scopes: vec![crate::MCP_SCOPE.to_owned()],
            })
            .expect("a test token always signs")
    }

    /// An access token of `user`, a member who only reads.
    pub fn user_token(&self, user: Uuid) -> String {
        self.sign_as(TokenKind::User, Some(user), None, None)
    }

    /// An access token of `user`, an instance administrator.
    pub fn admin_token(&self, user: Uuid) -> String {
        self.sign_as(TokenKind::User, Some(user), None, Some(InstanceRole::Admin))
    }

    /// An access token of a service key with `scopes`.
    pub fn service_token(&self, scopes: &[&str]) -> String {
        self.sign_with(
            TokenKind::Service,
            Some(Uuid::new_v4()),
            None,
            None,
            scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        )
    }

    fn sign(&self, kind: TokenKind, id: Option<Uuid>, project: Option<ProjectId>) -> String {
        self.sign_as(kind, id, project, None)
    }

    fn sign_as(
        &self,
        kind: TokenKind,
        id: Option<Uuid>,
        project: Option<ProjectId>,
        instance_role: Option<InstanceRole>,
    ) -> String {
        self.sign_with(kind, id, project, instance_role, Vec::new())
    }

    fn sign_with(
        &self,
        kind: TokenKind,
        id: Option<Uuid>,
        project: Option<ProjectId>,
        instance_role: Option<InstanceRole>,
        scopes: Vec<String>,
    ) -> String {
        let now = Utc::now().timestamp();
        self.key
            .sign(&AccessClaims {
                iss: TEST_ISSUER.to_owned(),
                aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
                sub: AccessClaims::subject(kind, id),
                iat: now,
                exp: now + TTL_SECONDS,
                jti: Uuid::new_v4(),
                kind,
                sid: None,
                project,
                idp: None,
                recovery: false,
                instance_role,
                act: None,
                scopes,
            })
            .expect("a test token always signs")
    }
}

#[async_trait]
impl KeySource for TestIssuer {
    async fn fetch(&self) -> Result<JwkSet, VerifyError> {
        Ok(JwkSet {
            keys: vec![self.key.public_jwk()],
        })
    }
}

#[async_trait]
impl CredentialExchange for TestIssuer {
    async fn exchange(&self, credential: &str) -> Result<ExchangedToken, ExchangeError> {
        let holder = self
            .credentials
            .lock()
            .expect("the credentials lock is never poisoned")
            .get(credential)
            .copied()
            .ok_or(ExchangeError::Refused)?;
        let (kind, id, project) = holder;
        Ok(ExchangedToken {
            access_token: self.sign(kind, id, project),
            expires_in: u64::try_from(TTL_SECONDS).unwrap_or_default(),
        })
    }
}
