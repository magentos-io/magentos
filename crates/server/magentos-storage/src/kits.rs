//! Kit settings: each scope's, kept in versions (see
//! `magentos_domain::run_profile` for how they add up).

use chrono::{DateTime, Utc};
use magentos_contracts::{
    KitSettings, KitSettingsResponse, Principal, ScopeRef, UserId, ValidationError,
    access_capability,
};
use magentos_domain::{
    catalog::Catalog,
    run_profile::{KitLayer, check_narrowing},
};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    access::{chain_in, snapshot_in},
    command::{Audited, Executed, NewEvent, request_hash},
};

const KIT_SET_SCOPE: &str = "kit_settings.set";

fn scope_key(scope: ScopeRef) -> Uuid {
    scope.id.unwrap_or(Uuid::nil())
}

impl Store {
    /// Sets a scope's kit settings, as a new version unless they equal the
    /// latest, which is then returned as it is. The caller needs
    /// `io.magentos.kit.manage` at the scope, and the settings may only narrow
    /// what the scopes above allow.
    pub async fn set_kit_settings(
        &self,
        by: &Principal,
        scope: ScopeRef,
        settings: KitSettings,
        catalog: &Catalog,
        idempotency_key: &str,
    ) -> Result<KitSettingsResponse, StorageError> {
        let hash = request_hash(KIT_SET_SCOPE, &(scope, &settings))?;
        let by = *by;
        self.run_command(
            KIT_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let chain = chain_in(&mut **transaction, scope).await?;
                let snapshot = snapshot_in(
                    &mut **transaction,
                    &by,
                    magentos_domain::access::Registry::built_in(),
                )
                .await?;
                if !snapshot
                    .access()
                    .decide(
                        &by,
                        access_capability::KIT_MANAGE,
                        &magentos_contracts::Params::none(),
                        &chain,
                    )
                    .allowed
                {
                    return Err(StorageError::AccessForbidden(
                        "kit settings need io.magentos.kit.manage here".into(),
                    ));
                }
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(format!("kit_settings:{}:{}", scope.scope, scope_key(scope)))
                    .execute(&mut **transaction)
                    .await?;
                let parents: Vec<ScopeRef> = chain
                    .0
                    .iter()
                    .copied()
                    .filter(|candidate| *candidate != scope)
                    .collect();
                let layers = layers_in(&mut **transaction, &parents).await?;
                check_narrowing(catalog, &layers, &settings).map_err(|message| {
                    StorageError::InvalidRequest(ValidationError::InvalidKit(message))
                })?;
                if let Some(latest) = latest(&mut **transaction, scope).await?
                    && latest.settings == settings
                {
                    return Ok(Executed {
                        response: latest,
                        events: Vec::new(),
                    });
                }
                let row: SettingsRow = sqlx::query_as(
                    "INSERT INTO kit_settings (scope, scope_id, version, settings, defined_by)
                     SELECT $1, $2, COALESCE(max(version), 0) + 1, $3, $4
                     FROM kit_settings WHERE scope = $1 AND scope_id = $2
                     RETURNING version, settings, defined_by, defined_at",
                )
                .bind(scope.scope.as_str())
                .bind(scope_key(scope))
                .bind(Json(&settings))
                .bind(by.actor_id())
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response(scope);
                let event = NewEvent::new(
                    "kit",
                    scope_key(scope),
                    "io.magentos.kit.settings_changed.v1",
                    &Audited::new(by.acting_user(), &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The latest settings of a scope, or none as version 0.
    pub async fn get_kit_settings(
        &self,
        scope: ScopeRef,
    ) -> Result<KitSettingsResponse, StorageError> {
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        Ok(latest(&mut connection, scope)
            .await?
            .unwrap_or(KitSettingsResponse {
                scope,
                version: 0,
                settings: KitSettings::default(),
                defined_by: None,
                defined_at: None,
            }))
    }

    /// The settings of every scope from the deployment down to `scope` that
    /// set some, widest first.
    pub async fn kit_settings_chain(
        &self,
        scope: ScopeRef,
    ) -> Result<Vec<KitSettingsResponse>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let chain = chain_in(&mut connection, scope).await?;
        let mut found = Vec::new();
        for scope in chain.0 {
            if let Some(settings) = latest(&mut connection, scope).await? {
                found.push(settings);
            }
        }
        Ok(found)
    }

    /// The layers a run at `scope` resolves against, widest first.
    pub async fn kit_layers(&self, scope: ScopeRef) -> Result<Vec<KitLayer>, StorageError> {
        Ok(self
            .kit_settings_chain(scope)
            .await?
            .into_iter()
            .map(|found| KitLayer {
                scope: found.scope,
                settings: found.settings,
            })
            .collect())
    }
}

async fn layers_in(
    connection: &mut PgConnection,
    scopes: &[ScopeRef],
) -> Result<Vec<KitLayer>, StorageError> {
    let mut layers = Vec::new();
    for scope in scopes {
        if let Some(found) = latest(connection, *scope).await? {
            layers.push(KitLayer {
                scope: found.scope,
                settings: found.settings,
            });
        }
    }
    Ok(layers)
}

async fn latest(
    connection: &mut PgConnection,
    scope: ScopeRef,
) -> Result<Option<KitSettingsResponse>, StorageError> {
    let row: Option<SettingsRow> = sqlx::query_as(
        "SELECT version, settings, defined_by, defined_at FROM kit_settings
         WHERE scope = $1 AND scope_id = $2 ORDER BY version DESC LIMIT 1",
    )
    .bind(scope.scope.as_str())
    .bind(scope_key(scope))
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row.map(|row| row.into_response(scope)))
}

#[derive(sqlx::FromRow)]
struct SettingsRow {
    version: i32,
    settings: Json<KitSettings>,
    defined_by: Option<Uuid>,
    defined_at: DateTime<Utc>,
}

impl SettingsRow {
    fn into_response(self, scope: ScopeRef) -> KitSettingsResponse {
        KitSettingsResponse {
            scope,
            version: self.version,
            settings: self.settings.0,
            defined_by: self.defined_by.map(UserId),
            defined_at: Some(self.defined_at),
        }
    }
}
