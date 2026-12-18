//! Daily exports: each finished day of each dataset written once as
//! Parquet, listed in the manifest, and written again after an erasure.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database and
//! exports to a folder of its own.

use crate::common;

use std::{fs::File, sync::Arc, time::Duration};

use common::{at, two_projects};
use magentos_analytics::exports::{Exported, Exporter, MANIFEST};
use object_store::{local::LocalFileSystem, path::Path};
use parquet::file::reader::{FileReader, SerializedFileReader};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

fn rows(path: &std::path::Path) -> Vec<parquet::record::Row> {
    let reader = SerializedFileReader::new(File::open(path).unwrap()).unwrap();
    reader
        .get_row_iter(None)
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn finished_days_are_exported_once_and_again_after_an_erasure(pool: PgPool) {
    let (first, _) = two_projects(&pool).await;
    let dir = std::env::temp_dir().join(format!("magentos-exports-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(LocalFileSystem::new_with_prefix(&dir).unwrap());
    let exporter = Exporter::with_store(
        pool.clone(),
        store,
        Path::from("facts"),
        Duration::from_secs(2 * 60 * 60),
    );

    // The fixtures start at 09:00: their day ends at minute 900, and is
    // not over two hours yet an hour later.
    let early = exporter.export(at(16 * 60)).await.unwrap();
    assert_eq!(early, Exported::default());

    // Attempts, changes, phases, checks, and usage; no points.
    let later = at(17 * 60 + 1);
    let exported = exporter.export(later).await.unwrap();
    assert_eq!(exported.partitions, 5, "{exported:?}");
    let day = dir.join("facts/attempts/day=2026-11-02/data.parquet");
    let attempts = rows(&day);
    assert_eq!(attempts.len(), 4, "two attempts per project");
    let text = format!("{attempts:?}");
    assert!(text.contains(&first.task.to_string()), "{text}");
    assert!(text.contains("integrated"));

    let manifest: Value =
        serde_json::from_slice(&std::fs::read(dir.join("facts").join(MANIFEST)).unwrap()).unwrap();
    let partitions = &manifest["datasets"]["attempts"]["partitions"];
    assert_eq!(partitions[0]["day"], "2026-11-02");
    assert_eq!(partitions[0]["rows"], 4);
    assert_eq!(
        partitions[0]["key"],
        "facts/attempts/day=2026-11-02/data.parquet"
    );
    assert_eq!(
        manifest["datasets"]["points"]["partitions"],
        serde_json::json!([])
    );
    assert_eq!(
        manifest["datasets"]["attempts"]["columns"][0],
        serde_json::json!({"name": "task_id", "type": "string"})
    );

    assert_eq!(
        exporter.export(later).await.unwrap(),
        Exported::default(),
        "once"
    );

    // An erasure: every partition is written again, without the identifier.
    sqlx::query("INSERT INTO erasures (event_id, erased_at) VALUES ('erasure', now() + interval '1 second')")
        .execute(&pool)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(exporter.export(later).await.unwrap().partitions, 5);

    std::fs::remove_dir_all(dir).unwrap();
}
