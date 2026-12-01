//! Daily exports of the facts, as Parquet files in object storage, with a
//! manifest listing them, for warehouses and notebooks.
//!
//! Each dataset is a query view, exported by day of its time column, which
//! is when a fact is finished: an attempt or change once ended, a report or
//! point when it happened. A day is exported once it is over and
//! [`ExportSettings::delay`] has passed, so late events have arrived; later
//! changes to it are not exported again, except after an erasure, which
//! writes every partition exported before it again so no copy keeps an
//! erased identifier.
//!
//! Exports read every project: the files are for the deployment's
//! operators, who decide who reads them.

use std::{collections::BTreeMap, sync::Arc, time::Duration as StdDuration};

use chrono::{DateTime, Days, NaiveDate, Utc};
use object_store::{ObjectStore, PutPayload, path::Path};
use parquet::{
    basic::{Compression, LogicalType, Repetition, TimeUnit, Type as Physical},
    data_type::{ByteArray, ByteArrayType, DoubleType, Int64Type},
    file::{properties::WriterProperties, writer::SerializedFileWriter},
    schema::types::Type,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgRow};
use thiserror::Error;
use tokio::sync::watch;
use url::Url;

use crate::db;

/// Most partitions one round writes.
const ROUND: i64 = 50;
/// The manifest, under the export location.
pub const MANIFEST: &str = "manifest.json";

/// A column's type, in PostgreSQL and in Parquet.
#[derive(Clone, Copy, Debug)]
enum Column {
    Text,
    Int,
    Float,
    Time,
}

/// A dataset: a view, the column it is partitioned by, and its columns.
pub struct Dataset {
    /// Its name, and its folder under the export location.
    pub name: &'static str,
    view: &'static str,
    time: &'static str,
    columns: &'static [(&'static str, Column)],
}

use Column::{Float, Int, Text, Time};

/// Every dataset exported.
pub const DATASETS: [Dataset; 6] = [
    Dataset {
        name: "attempts",
        view: "attempts",
        time: "ended_at",
        columns: &[
            ("task_id", Text),
            ("lease_epoch", Int),
            ("project_id", Text),
            ("repository_id", Text),
            ("agent_id", Text),
            ("harness", Text),
            ("model", Text),
            ("attempt", Int),
            ("claimed_at", Time),
            ("proposed_at", Time),
            ("change_id", Text),
            ("ended_at", Time),
            ("outcome", Text),
            ("trust", Text),
            ("duration_seconds", Float),
            ("time_to_claim_seconds", Float),
        ],
    },
    Dataset {
        name: "changes",
        view: "changes",
        time: "ended_at",
        columns: &[
            ("change_id", Text),
            ("task_id", Text),
            ("repository_id", Text),
            ("project_id", Text),
            ("agent_id", Text),
            ("harness", Text),
            ("model", Text),
            ("lease_epoch", Int),
            ("proposed_at", Time),
            ("validated_at", Time),
            ("approved_at", Time),
            ("ended_at", Time),
            ("status", Text),
            ("trust", Text),
            ("integration_seconds", Float),
            ("lead_seconds", Float),
        ],
    },
    Dataset {
        name: "phases",
        view: "phases",
        time: "ended_at",
        columns: &[
            ("task_id", Text),
            ("lease_epoch", Int),
            ("project_id", Text),
            ("repository_id", Text),
            ("agent_id", Text),
            ("harness", Text),
            ("model", Text),
            ("phase", Text),
            ("outcome", Text),
            ("started_at", Time),
            ("ended_at", Time),
            ("trust", Text),
            ("duration_seconds", Float),
        ],
    },
    Dataset {
        name: "checks",
        view: "checks",
        time: "ended_at",
        columns: &[
            ("task_id", Text),
            ("lease_epoch", Int),
            ("project_id", Text),
            ("repository_id", Text),
            ("agent_id", Text),
            ("harness", Text),
            ("model", Text),
            ("name", Text),
            ("outcome", Text),
            ("started_at", Time),
            ("ended_at", Time),
            ("trust", Text),
            ("duration_seconds", Float),
        ],
    },
    Dataset {
        name: "usage",
        view: "usage",
        time: "at",
        columns: &[
            ("task_id", Text),
            ("lease_epoch", Int),
            ("project_id", Text),
            ("repository_id", Text),
            ("agent_id", Text),
            ("harness", Text),
            ("model", Text),
            ("at", Time),
            ("trust", Text),
            ("input_tokens", Float),
            ("output_tokens", Float),
            ("cache_read_tokens", Float),
            ("cache_write_tokens", Float),
            ("total_tokens", Float),
            ("price_id", Text),
            ("cost_usd", Float),
        ],
    },
    Dataset {
        name: "points",
        view: "points",
        time: "at",
        columns: &[
            ("project_id", Text),
            ("agent_id", Text),
            ("harness", Text),
            ("model", Text),
            ("name", Text),
            ("unit", Text),
            ("kind", Text),
            ("service", Text),
            ("at", Time),
            ("value", Float),
            ("count", Float),
            ("trust", Text),
        ],
    },
];

/// Where exports go, and when a day is ready.
#[derive(Clone, Debug)]
pub struct ExportSettings {
    /// `s3://bucket/prefix`, or `file:///path` for a local folder.
    pub url: Url,
    /// How long after a day ends it is exported.
    pub delay: StdDuration,
}

/// Why an export failed.
#[derive(Debug, Error)]
pub enum ExportError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The object store refused or failed.
    #[error("object store: {0}")]
    Store(#[from] object_store::Error),
    /// A Parquet file could not be written.
    #[error("parquet: {0}")]
    Parquet(#[from] parquet::errors::ParquetError),
}

/// What a round exported.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Exported {
    /// Partitions written.
    pub partitions: usize,
    /// Rows in them.
    pub rows: u64,
}

/// A partition as `exports` records it: dataset, day, key, rows, bytes,
/// SHA-256, and when it was exported.
type Partition = (String, NaiveDate, String, i64, i64, String, DateTime<Utc>);

/// Writes datasets to an object store.
pub struct Exporter {
    pool: PgPool,
    store: Arc<dyn ObjectStore>,
    prefix: Path,
    delay: chrono::Duration,
}

impl Exporter {
    /// An exporter to `settings.url`, with credentials for S3 from the
    /// `AWS_*` variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
    /// `AWS_REGION`, `AWS_ENDPOINT`, `AWS_ALLOW_HTTP`).
    pub fn new(pool: PgPool, settings: &ExportSettings) -> Result<Self, ExportError> {
        let options = std::env::vars()
            .filter(|(name, _)| name.starts_with("AWS_"))
            .map(|(name, value)| (name.to_ascii_lowercase(), value));
        let (store, prefix) = object_store::parse_url_opts(&settings.url, options)?;
        Ok(Self::with_store(
            pool,
            Arc::from(store),
            prefix,
            settings.delay,
        ))
    }

    /// An exporter to `store`, under `prefix`.
    pub fn with_store(
        pool: PgPool,
        store: Arc<dyn ObjectStore>,
        prefix: Path,
        delay: StdDuration,
    ) -> Self {
        Self {
            pool,
            store,
            prefix,
            delay: chrono::Duration::from_std(delay).unwrap_or(chrono::Duration::MAX),
        }
    }

    /// Exports the days ready at `now` that are not exported yet, or were
    /// before the last erasure, then writes the manifest.
    pub async fn export(&self, now: DateTime<Utc>) -> Result<Exported, ExportError> {
        let mut exported = Exported::default();
        // The first day not over `delay` ago.
        let open = (now - self.delay).date_naive();
        for dataset in &DATASETS {
            let due: Vec<NaiveDate> = sqlx::query_scalar(&format!(
                "SELECT day FROM (
                     SELECT DISTINCT ({time} AT TIME ZONE 'UTC')::date AS day
                     FROM {view} WHERE {time} < $1::date
                 ) days
                 WHERE NOT EXISTS (
                     SELECT 1 FROM exports
                     WHERE exports.dataset = $2 AND exports.day = days.day
                       AND exports.exported_at >= COALESCE(
                           (SELECT max(erased_at) FROM erasures), '-infinity')
                 )
                 ORDER BY day LIMIT $3",
                time = dataset.time,
                view = dataset.view,
            ))
            .bind(open)
            .bind(dataset.name)
            .bind(ROUND)
            .fetch_all(&self.pool)
            .await?;
            for day in due {
                exported.rows += self.partition(dataset, day).await?;
                exported.partitions += 1;
            }
        }
        if exported.partitions > 0 {
            self.manifest(now).await?;
        }
        Ok(exported)
    }

    /// The key of a partition.
    pub fn key(&self, dataset: &str, day: NaiveDate) -> Path {
        self.prefix
            .child(dataset)
            .child(format!("day={day}"))
            .child("data.parquet")
    }

    async fn partition(&self, dataset: &Dataset, day: NaiveDate) -> Result<u64, ExportError> {
        let select: Vec<String> = dataset
            .columns
            .iter()
            .map(|(name, column)| match column {
                Text => format!("{name}::text"),
                Int => format!("{name}::int8"),
                Float => format!("{name}::float8"),
                Time => format!("(extract(epoch FROM {name}) * 1000000)::int8"),
            })
            .collect();
        let next = day.checked_add_days(Days::new(1)).unwrap_or(day);
        let mut transaction = db::begin_change(&self.pool, "exports.read", None).await?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *transaction)
            .await?;
        let rows = sqlx::query(&format!(
            "SELECT {} FROM {} WHERE {time} >= $1::date AND {time} < $2::date ORDER BY {time}",
            select.join(", "),
            dataset.view,
            time = dataset.time,
        ))
        .bind(day)
        .bind(next)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let bytes = parquet(dataset, &rows)?;
        let digest = hex(&Sha256::digest(&bytes));
        let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        let key = self.key(dataset.name, day);
        self.store.put(&key, PutPayload::from(bytes)).await?;
        let count = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let mut transaction = db::begin_change(&self.pool, "exports.write", None).await?;
        sqlx::query(
            "INSERT INTO exports (dataset, day, key, rows, bytes, sha256, exported_at)
             VALUES ($1, $2, $3, $4, $5, $6, now())
             ON CONFLICT (dataset, day) DO UPDATE
             SET key = EXCLUDED.key, rows = EXCLUDED.rows, bytes = EXCLUDED.bytes,
                 sha256 = EXCLUDED.sha256, exported_at = EXCLUDED.exported_at",
        )
        .bind(dataset.name)
        .bind(day)
        .bind(key.as_ref())
        .bind(i64::try_from(count).unwrap_or(i64::MAX))
        .bind(size)
        .bind(&digest)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(count)
    }

    /// Writes `manifest.json`: every dataset, its columns, and its
    /// partitions.
    async fn manifest(&self, now: DateTime<Utc>) -> Result<(), ExportError> {
        let partitions: Vec<Partition> = sqlx::query_as(
            "SELECT dataset, day, key, rows, bytes, sha256, exported_at
                 FROM exports ORDER BY dataset, day",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut datasets = BTreeMap::new();
        for dataset in &DATASETS {
            let columns: Vec<_> = dataset
                .columns
                .iter()
                .map(|(name, column)| {
                    let kind = match column {
                        Text => "string",
                        Int => "int64",
                        Float => "double",
                        Time => "timestamp_us_utc",
                    };
                    json!({"name": name, "type": kind})
                })
                .collect();
            let listed: Vec<_> = partitions
                .iter()
                .filter(|partition| partition.0 == dataset.name)
                .map(|(_, day, key, rows, bytes, sha256, exported_at)| {
                    json!({
                        "day": day, "key": key, "rows": rows, "bytes": bytes,
                        "sha256": sha256, "exported_at": exported_at,
                    })
                })
                .collect();
            datasets.insert(
                dataset.name,
                json!({"partitioned_by": dataset.time, "columns": columns, "partitions": listed}),
            );
        }
        let manifest = json!({"version": 1, "generated_at": now, "datasets": datasets});
        let body = serde_json::to_vec_pretty(&manifest).expect("a manifest serializes");
        self.store
            .put(&self.prefix.child(MANIFEST), PutPayload::from(body))
            .await?;
        Ok(())
    }
}

/// `rows` as one Parquet file, compressed with Snappy.
fn parquet(dataset: &Dataset, rows: &[PgRow]) -> Result<Vec<u8>, ExportError> {
    let fields = dataset
        .columns
        .iter()
        .map(|(name, column)| {
            let (physical, logical) = match column {
                Text => (Physical::BYTE_ARRAY, Some(LogicalType::String)),
                Int => (Physical::INT64, None),
                Float => (Physical::DOUBLE, None),
                Time => (
                    Physical::INT64,
                    Some(LogicalType::Timestamp(parquet::basic::TimestampType {
                        is_adjusted_to_u_t_c: true,
                        unit: TimeUnit::MICROS,
                    })),
                ),
            };
            Type::primitive_type_builder(name, physical)
                .with_repetition(Repetition::OPTIONAL)
                .with_logical_type(logical)
                .build()
                .map(Arc::new)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let schema = Arc::new(
        Type::group_type_builder(dataset.name)
            .with_fields(fields)
            .build()?,
    );
    let properties = Arc::new(
        WriterProperties::builder()
            .set_compression(Compression::SNAPPY)
            .build(),
    );
    let mut writer = SerializedFileWriter::new(Vec::new(), schema, properties)?;
    let mut group = writer.next_row_group()?;
    let mut index = 0;
    while let Some(mut column) = group.next_column()? {
        let kind = dataset.columns[index].1;
        let mut levels = Vec::with_capacity(rows.len());
        match kind {
            Text => {
                let mut values = Vec::new();
                for row in rows {
                    let value: Option<String> = row.try_get(index).map_err(sqlx_parquet)?;
                    levels.push(i16::from(value.is_some()));
                    values.extend(value.map(|text| ByteArray::from(text.into_bytes())));
                }
                column
                    .typed::<ByteArrayType>()
                    .write_batch(&values, Some(&levels), None)?;
            }
            Int | Time => {
                let mut values = Vec::new();
                for row in rows {
                    let value: Option<i64> = row.try_get(index).map_err(sqlx_parquet)?;
                    levels.push(i16::from(value.is_some()));
                    values.extend(value);
                }
                column
                    .typed::<Int64Type>()
                    .write_batch(&values, Some(&levels), None)?;
            }
            Float => {
                let mut values = Vec::new();
                for row in rows {
                    let value: Option<f64> = row.try_get(index).map_err(sqlx_parquet)?;
                    levels.push(i16::from(value.is_some()));
                    values.extend(value);
                }
                column
                    .typed::<DoubleType>()
                    .write_batch(&values, Some(&levels), None)?;
            }
        }
        column.close()?;
        index += 1;
    }
    group.close()?;
    Ok(writer.into_inner()?)
}

fn sqlx_parquet(error: sqlx::Error) -> parquet::errors::ParquetError {
    parquet::errors::ParquetError::General(format!("reading a row: {error}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Exports every hour until `shutdown` turns `true`.
pub async fn maintain(exporter: Exporter, mut shutdown: watch::Receiver<bool>) {
    loop {
        match exporter.export(Utc::now()).await {
            Ok(exported) if exported.partitions > 0 => {
                tracing::info!(?exported, "exported facts");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "exporting facts failed; retrying"),
        }
        tokio::select! {
            () = tokio::time::sleep(StdDuration::from_secs(60 * 60)) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}
