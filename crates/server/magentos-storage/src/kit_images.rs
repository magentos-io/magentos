//! Kit images: requested by a person, built by an agent that may build, and
//! accepted only when what was built is what the control plane rendered.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentId, ImageStatus, KitImage, Params, Principal, RepoKitConfig, ReportImageBuild,
    RequestImageBuild, ScopeChain, ScopeRef, TaskOverrides, ToolRef, UserId, ValidationError,
    access_capability,
};
use magentos_domain::{
    access::Registry,
    catalog::{Catalog, RepoFacts},
    image,
    run_profile::{ProfileInput, resolve},
};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    access::{chain_in, snapshot_in},
    command::{Audited, Executed, NewEvent, request_hash},
};

const REQUEST_SCOPE: &str = "kit_image.request";
const CLAIM_SCOPE: &str = "kit_image.claim";
const REPORT_SCOPE: &str = "kit_image.report";

const SELECT: &str = "SELECT id, scope, scope_id, pack_id, pack_version, dockerfile,
        dockerfile_sha256, base, baked, status, requested_by, requested_at, built_by, image_ref,
        digest, reason, verified_at FROM kit_images";

fn scope_key(scope: ScopeRef) -> Uuid {
    scope.id.unwrap_or(Uuid::nil())
}

fn invalid(message: impl Into<String>) -> StorageError {
    StorageError::InvalidRequest(ValidationError::InvalidKit(message.into()))
}

fn digest_ok(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

impl Store {
    /// Asks for an image of `pack` at `scope`, rendered from the scope's
    /// settings. The caller needs `io.magentos.kit.image.build` there.
    pub async fn request_image_build(
        &self,
        by: &Principal,
        request: RequestImageBuild,
        catalog: &Catalog,
        idempotency_key: &str,
    ) -> Result<KitImage, StorageError> {
        let hash = request_hash(REQUEST_SCOPE, &request)?;
        let by = *by;
        self.run_command(
            REQUEST_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let chain = chain_in(transaction, request.scope).await?;
                let snapshot = snapshot_in(transaction, &by, Registry::built_in()).await?;
                if !snapshot
                    .access()
                    .decide(
                        &by,
                        access_capability::KIT_IMAGE_BUILD,
                        &Params::none(),
                        &chain,
                    )
                    .allowed
                {
                    return Err(StorageError::AccessForbidden(
                        "building an image needs io.magentos.kit.image.build here".into(),
                    ));
                }
                let layers = layers_of(transaction, &chain).await?;
                let repo = RepoKitConfig {
                    pack: Some(request.pack.clone()),
                    ..RepoKitConfig::default()
                };
                let profile = resolve(&ProfileInput {
                    catalog,
                    layers: &layers,
                    facts: &RepoFacts::default(),
                    repo: &repo,
                    task: &TaskOverrides::default(),
                    baked: &BTreeSet::new(),
                })
                .map_err(|error| invalid(error.to_string()))?;
                if !profile.kits_enabled {
                    return Err(invalid("kits are off at this scope"));
                }
                let plan = image::render(&profile, catalog).map_err(invalid)?;
                let pack = profile.pack.clone().ok_or_else(|| invalid("no pack"))?;
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO kit_images
                        (id, scope, scope_id, pack_id, pack_version, dockerfile,
                         dockerfile_sha256, base, baked, requested_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                )
                .bind(id)
                .bind(request.scope.scope.as_str())
                .bind(scope_key(request.scope))
                .bind(&pack.id)
                .bind(&pack.version)
                .bind(&plan.dockerfile)
                .bind(&plan.sha256)
                .bind(&plan.base)
                .bind(Json(&plan.baked))
                .bind(by.actor_id())
                .execute(&mut **transaction)
                .await?;
                let image = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "kit",
                    id,
                    "io.magentos.kit.image_requested.v1",
                    &Audited::new(by.acting_user(), &image),
                )?;
                Ok(Executed {
                    response: image,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Gives an agent that may build the oldest build waiting in its project,
    /// or none.
    pub async fn claim_image_build(
        &self,
        agent: &Principal,
        idempotency_key: &str,
    ) -> Result<Option<KitImage>, StorageError> {
        let Principal::Agent(principal) = *agent else {
            return Err(StorageError::AccessForbidden(
                "only an agent builds images".into(),
            ));
        };
        let hash = request_hash(CLAIM_SCOPE, &principal.agent_id.0)?;
        let agent = *agent;
        self.run_command(
            CLAIM_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let project = ScopeRef::project(principal.project_id.0);
                let chain = chain_in(transaction, project).await?;
                let snapshot = snapshot_in(transaction, &agent, Registry::built_in()).await?;
                if !snapshot
                    .access()
                    .decide(
                        &agent,
                        access_capability::KIT_IMAGE_BUILD,
                        &Params::none(),
                        &chain,
                    )
                    .allowed
                {
                    return Ok(Executed {
                        response: None,
                        events: Vec::new(),
                    });
                }
                let waiting: Vec<ImageRow> = sqlx::query_as(&format!(
                    "{SELECT} WHERE status = 'requested' ORDER BY requested_at LIMIT 50
                     FOR UPDATE SKIP LOCKED"
                ))
                .fetch_all(&mut **transaction)
                .await?;
                for row in waiting {
                    let image = row.into_image()?;
                    let image_chain = chain_in(transaction, image.scope).await?;
                    // Its scope contains the agent's project, or is inside it.
                    if !(chain.covers(&image.scope) || image_chain.covers(&project)) {
                        continue;
                    }
                    sqlx::query(
                        "UPDATE kit_images SET status = 'building', built_by = $2 WHERE id = $1",
                    )
                    .bind(image.id)
                    .bind(principal.agent_id.0)
                    .execute(&mut **transaction)
                    .await?;
                    let claimed = fetch(transaction, image.id).await?;
                    let event = NewEvent::new(
                        "kit",
                        claimed.id,
                        "io.magentos.kit.image_claimed.v1",
                        &claimed,
                    )?;
                    return Ok(Executed {
                        response: Some(claimed),
                        events: vec![event],
                    });
                }
                Ok(Executed {
                    response: None,
                    events: Vec::new(),
                })
            },
        )
        .await
    }

    /// What a build reports. The image is accepted only when the Dockerfile it
    /// built is the one rendered, and its digest is well formed.
    pub async fn report_image_build(
        &self,
        agent: &Principal,
        id: Uuid,
        report: ReportImageBuild,
        idempotency_key: &str,
    ) -> Result<KitImage, StorageError> {
        let Principal::Agent(principal) = *agent else {
            return Err(StorageError::AccessForbidden(
                "only an agent reports a build".into(),
            ));
        };
        let hash = request_hash(REPORT_SCOPE, &(id, &report))?;
        self.run_command(
            REPORT_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row: Option<ImageRow> =
                    sqlx::query_as(&format!("{SELECT} WHERE id = $1 FOR UPDATE"))
                        .bind(id)
                        .fetch_optional(&mut **transaction)
                        .await?;
                let image = row.ok_or(StorageError::KitImageNotFound)?.into_image()?;
                if image.built_by != Some(principal.agent_id) {
                    return Err(StorageError::AccessForbidden(
                        "only the agent that builds an image reports it".into(),
                    ));
                }
                if image.status != ImageStatus::Building {
                    return Err(StorageError::AccessConflict(format!(
                        "the build is already {}",
                        image.status.as_str()
                    )));
                }
                let tail: String = report
                    .log
                    .chars()
                    .rev()
                    .take(2000)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let (status, reason) = if !report.ok {
                    (ImageStatus::Failed, Some(tail))
                } else if report.dockerfile_sha256 != image.dockerfile_sha256 {
                    (
                        ImageStatus::Rejected,
                        Some(format!(
                            "the runner built a Dockerfile with the hash {}, not the rendered {}",
                            report.dockerfile_sha256, image.dockerfile_sha256
                        )),
                    )
                } else if report
                    .digest
                    .as_deref()
                    .is_none_or(|digest| !digest_ok(digest))
                    || report.image_ref.as_deref().is_none_or(str::is_empty)
                {
                    (
                        ImageStatus::Failed,
                        Some("the report names no image reference and sha256 digest".into()),
                    )
                } else {
                    (ImageStatus::Verified, None)
                };
                let verified = status == ImageStatus::Verified;
                sqlx::query(
                    "UPDATE kit_images
                     SET status = $2, reason = $3, image_ref = $4, digest = $5,
                         verified_at = CASE WHEN $2 = 'verified' THEN now() END
                     WHERE id = $1",
                )
                .bind(id)
                .bind(status.as_str())
                .bind(reason)
                .bind(verified.then(|| report.image_ref.clone()).flatten())
                .bind(verified.then(|| report.digest.clone()).flatten())
                .execute(&mut **transaction)
                .await?;
                let updated = fetch(transaction, id).await?;
                let event =
                    NewEvent::new("kit", id, "io.magentos.kit.image_reported.v1", &updated)?;
                Ok(Executed {
                    response: updated,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The images requested at `scope` and the scopes above it, newest first.
    pub async fn list_kit_images(&self, scope: ScopeRef) -> Result<Vec<KitImage>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let chain = chain_in(&mut connection, scope).await?;
        let mut images = Vec::new();
        for scope in &chain.0 {
            let rows: Vec<ImageRow> = sqlx::query_as(&format!(
                "{SELECT} WHERE scope = $1 AND scope_id = $2 ORDER BY requested_at DESC LIMIT 100"
            ))
            .bind(scope.scope.as_str())
            .bind(scope_key(*scope))
            .fetch_all(&mut *connection)
            .await?;
            for row in rows {
                images.push(row.into_image()?);
            }
        }
        images.sort_by_key(|image| std::cmp::Reverse(image.requested_at));
        Ok(images)
    }

    /// One image build.
    pub async fn get_kit_image(&self, id: Uuid) -> Result<KitImage, StorageError> {
        let mut connection = self.pool.acquire().await?;
        fetch(&mut connection, id).await
    }

    /// The newest verified image of `pack` for a chain of scopes, the
    /// narrowest scope's first, as the reference runs use, with what it bakes.
    pub async fn verified_image(
        &self,
        chain: &ScopeChain,
        pack: &str,
    ) -> Result<Option<(String, Vec<ToolRef>)>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        for scope in chain.0.iter().rev() {
            let row: Option<ImageRow> = sqlx::query_as(&format!(
                "{SELECT} WHERE scope = $1 AND scope_id = $2 AND pack_id = $3
                   AND status = 'verified' ORDER BY verified_at DESC LIMIT 1"
            ))
            .bind(scope.scope.as_str())
            .bind(scope_key(*scope))
            .bind(pack)
            .fetch_optional(&mut *connection)
            .await?;
            if let Some(row) = row {
                let image = row.into_image()?;
                // The reference the runner reported: `name@digest` when the image
                // was pushed, the local tag when it stays on the builder.
                if let Some(reference) = image.image_ref {
                    return Ok(Some((reference, image.baked)));
                }
            }
        }
        Ok(None)
    }
}

async fn layers_of(
    connection: &mut PgConnection,
    chain: &ScopeChain,
) -> Result<Vec<magentos_domain::run_profile::KitLayer>, StorageError> {
    let mut layers = Vec::new();
    for scope in &chain.0 {
        let row: Option<(sqlx::types::Json<magentos_contracts::KitSettings>,)> = sqlx::query_as(
            "SELECT settings FROM kit_settings WHERE scope = $1 AND scope_id = $2
             ORDER BY version DESC LIMIT 1",
        )
        .bind(scope.scope.as_str())
        .bind(scope_key(*scope))
        .fetch_optional(&mut *connection)
        .await?;
        if let Some((settings,)) = row {
            layers.push(magentos_domain::run_profile::KitLayer {
                scope: *scope,
                settings: settings.0,
            });
        }
    }
    Ok(layers)
}

async fn fetch(connection: &mut PgConnection, id: Uuid) -> Result<KitImage, StorageError> {
    let row: Option<ImageRow> = sqlx::query_as(&format!("{SELECT} WHERE id = $1"))
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?;
    row.ok_or(StorageError::KitImageNotFound)?.into_image()
}

#[derive(sqlx::FromRow)]
struct ImageRow {
    id: Uuid,
    scope: String,
    scope_id: Uuid,
    pack_id: String,
    pack_version: String,
    dockerfile: String,
    dockerfile_sha256: String,
    base: String,
    baked: Json<Vec<ToolRef>>,
    status: String,
    requested_by: Option<Uuid>,
    requested_at: DateTime<Utc>,
    built_by: Option<Uuid>,
    image_ref: Option<String>,
    digest: Option<String>,
    reason: Option<String>,
    verified_at: Option<DateTime<Utc>>,
}

impl ImageRow {
    fn into_image(self) -> Result<KitImage, StorageError> {
        let scope = magentos_contracts::AccessScope::parse(&self.scope)
            .ok_or(StorageError::InvalidStoredAccess)?;
        Ok(KitImage {
            id: self.id,
            scope: ScopeRef {
                scope,
                id: (scope != magentos_contracts::AccessScope::Deployment).then_some(self.scope_id),
            },
            pack_id: self.pack_id,
            pack_version: self.pack_version,
            dockerfile: self.dockerfile,
            dockerfile_sha256: self.dockerfile_sha256,
            base: self.base,
            baked: self.baked.0,
            status: ImageStatus::parse(&self.status).ok_or(StorageError::InvalidStoredAccess)?,
            requested_by: self.requested_by.map(UserId),
            requested_at: self.requested_at,
            built_by: self.built_by.map(AgentId),
            image_ref: self.image_ref,
            digest: self.digest,
            reason: self.reason,
            verified_at: self.verified_at,
        })
    }
}
