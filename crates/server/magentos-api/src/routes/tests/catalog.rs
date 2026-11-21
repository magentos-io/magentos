//! HTTP-level tests for renaming and moving catalog resources.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::{app, get, offline_app, post, project_body, seed_owner, seed_repository, send};

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_organisation_is_renamed_to_a_free_name_only(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    post(
        &app,
        "/v1/organizations",
        Some("globex"),
        json!({"name": "globex"}),
    )
    .await;
    let path = format!("/v1/organizations/{}", Uuid::nil());

    let (status, renamed) = send(
        &app,
        Method::PATCH,
        &path,
        None,
        Some("rename"),
        Some(json!({"name": "acme"})),
    )
    .await;
    let (taken, error) = send(
        &app,
        Method::PATCH,
        &path,
        None,
        Some("taken"),
        Some(json!({"name": "globex"})),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "acme");
    assert_eq!(taken, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "CONFLICT");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_move_is_previewed_refused_then_forced(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, _, repository_id) = seed_repository(&app).await;
    let (_, other) = post(&app, "/v1/projects", Some("beta"), project_body("beta")).await;
    let other_id = other["id"].as_str().unwrap();
    let path = format!("/v1/repositories/{repository_id}/move");

    let (status, preview) = get(&app, &format!("{path}?project_id={other_id}")).await;
    let (refused, error) = post(
        &app,
        &path,
        Some("refused"),
        json!({"project_id": other_id}),
    )
    .await;
    let (forced, report) = post(
        &app,
        &path,
        Some("forced"),
        json!({"project_id": other_id, "force": true}),
    )
    .await;
    let (_, moved) = get(&app, &format!("/v1/repositories/{repository_id}")).await;

    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["blockers"], json!([]));
    assert_eq!(preview["detached"][0]["resource"], "repository");
    assert_eq!(refused, StatusCode::CONFLICT, "{error}");
    assert_eq!(forced, StatusCode::OK, "{report}");
    assert_eq!(report, preview);
    assert_eq!(moved["project_id"], other["id"]);
    assert_eq!(moved["connection_id"], json!(null));
}

#[tokio::test]
async fn a_project_move_preview_needs_an_owner() {
    let path = format!("/v1/projects/{}/move", Uuid::new_v4());

    let (status, error) = send(&offline_app(), Method::GET, &path, None, None, None).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "VALIDATION_FAILED");
}
