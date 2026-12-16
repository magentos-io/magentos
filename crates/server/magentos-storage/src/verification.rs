//! Verification settings: each scope's sizes, kept in versions.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    EffectiveVerificationResponse, GuardrailScope, UserId, ValidationError, VerificationSettings,
    VerificationSettingsResponse,
};
use magentos_domain::verification::Settings;
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
};

const VERIFICATION_SET_SCOPE: &str = "verification_settings.set";

impl Store {
    /// Sets a scope's verification settings, as a new version unless they
    /// equal the latest, which is then returned as it is. Settings that no
    /// reviewers could satisfy are refused.
    pub async fn set_verification_settings(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
        settings: VerificationSettings,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<VerificationSettingsResponse, StorageError> {
        Settings::from(settings).validate().map_err(|error| {
            StorageError::InvalidRequest(ValidationError::InvalidVerification(error.to_string()))
        })?;
        self.ensure_guardrail_scope(scope, scope_id).await?;
        let hash = request_hash(VERIFICATION_SET_SCOPE, &(scope, scope_id, settings))?;
        self.run_command(
            VERIFICATION_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(format!(
                        "verification_settings:{}:{scope_id}",
                        scope.as_str()
                    ))
                    .execute(&mut **transaction)
                    .await?;
                if let Some(latest) = latest(transaction, scope, scope_id).await?
                    && latest.settings == settings
                {
                    return Ok(Executed {
                        response: latest,
                        events: Vec::new(),
                    });
                }
                let row: SettingsRow = sqlx::query_as(
                    "INSERT INTO verification_settings
                         (scope, scope_id, version, settings, defined_by)
                     SELECT $1, $2, COALESCE(max(version), 0) + 1, $3, $4
                     FROM verification_settings WHERE scope = $1 AND scope_id = $2
                     RETURNING version, settings, defined_by, defined_at",
                )
                .bind(scope.as_str())
                .bind(scope_id)
                .bind(Json(settings))
                .bind(actor.map(|actor| actor.0))
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response(scope, scope_id);
                let event = NewEvent::new(
                    scope.as_str(),
                    scope_id,
                    "io.magentos.verification.settings_changed.v1",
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

    /// The latest settings of a scope, or the defaults as version 0 when it
    /// never set any.
    pub async fn get_verification_settings(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
    ) -> Result<VerificationSettingsResponse, StorageError> {
        self.ensure_guardrail_scope(scope, scope_id).await?;
        let mut transaction = self.begin_read().await?;
        let found = latest(&mut transaction, scope, scope_id).await?;
        transaction.commit().await?;
        Ok(found.unwrap_or(VerificationSettingsResponse {
            scope,
            scope_id,
            version: 0,
            settings: VerificationSettings::default(),
            defined_by: None,
            defined_at: None,
        }))
    }

    /// The settings in force for a scope: the widest scope's, tightened by
    /// each narrower one. A scope that set none is left out, and a scope with
    /// none anywhere gets the defaults.
    pub async fn effective_verification(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
    ) -> Result<EffectiveVerificationResponse, StorageError> {
        self.ensure_guardrail_scope(scope, scope_id).await?;
        let mut transaction = self.begin_read().await?;
        let mut from = Vec::new();
        for (parent, parent_id) in self.parent_scopes(scope, scope_id).await? {
            if let Some(found) = latest(&mut transaction, parent, parent_id).await? {
                from.push(found);
            }
        }
        transaction.commit().await?;
        from.sort_by_key(|found| match found.scope {
            GuardrailScope::Organization => 0,
            GuardrailScope::Project => 1,
            GuardrailScope::Repository => 2,
        });
        let settings = from
            .iter()
            .map(|found| Settings::from(found.settings))
            .reduce(Settings::tighten)
            .map(VerificationSettings::from)
            .unwrap_or_default();
        Ok(EffectiveVerificationResponse { settings, from })
    }

    /// The scope and every wider one, widest first.
    async fn parent_scopes(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
    ) -> Result<Vec<(GuardrailScope, Uuid)>, StorageError> {
        let mut scopes = Vec::new();
        match scope {
            GuardrailScope::Organization => scopes.push((scope, scope_id)),
            GuardrailScope::Project => {
                let organization: Option<Uuid> =
                    sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
                        .bind(scope_id)
                        .fetch_one(&self.pool)
                        .await?;
                scopes.extend(organization.map(|id| (GuardrailScope::Organization, id)));
                scopes.push((scope, scope_id));
            }
            GuardrailScope::Repository => {
                let (project, organization): (Uuid, Option<Uuid>) = sqlx::query_as(
                    "SELECT r.project_id, p.organization_id
                     FROM repositories r JOIN projects p ON p.id = r.project_id
                     WHERE r.id = $1",
                )
                .bind(scope_id)
                .fetch_one(&self.pool)
                .await?;
                scopes.extend(organization.map(|id| (GuardrailScope::Organization, id)));
                scopes.push((GuardrailScope::Project, project));
                scopes.push((scope, scope_id));
            }
        }
        Ok(scopes)
    }
}

async fn latest(
    connection: &mut PgConnection,
    scope: GuardrailScope,
    scope_id: Uuid,
) -> Result<Option<VerificationSettingsResponse>, StorageError> {
    let row: Option<SettingsRow> = sqlx::query_as(
        "SELECT version, settings, defined_by, defined_at FROM verification_settings
         WHERE scope = $1 AND scope_id = $2 ORDER BY version DESC LIMIT 1",
    )
    .bind(scope.as_str())
    .bind(scope_id)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row.map(|row| row.into_response(scope, scope_id)))
}

#[derive(sqlx::FromRow)]
struct SettingsRow {
    version: i32,
    settings: Json<VerificationSettings>,
    defined_by: Option<Uuid>,
    defined_at: DateTime<Utc>,
}

impl SettingsRow {
    fn into_response(self, scope: GuardrailScope, scope_id: Uuid) -> VerificationSettingsResponse {
        VerificationSettingsResponse {
            scope,
            scope_id,
            version: self.version,
            settings: self.settings.0,
            defined_by: self.defined_by.map(UserId),
            defined_at: Some(self.defined_at),
        }
    }
}
