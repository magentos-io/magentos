//! What model tokens cost: built-in list prices, written at startup, and
//! prices administrators define through the API. The `usage` view costs
//! each usage at the price in force when it happened.

use magentos_contracts::{Price, PriceDefinition, PriceList, PriceOrigin, validate_price};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{db, error::AnalyticsError};

const BUILT_IN: &str = include_str!("pricing.toml");

#[derive(Deserialize)]
struct File {
    prices: Vec<PriceDefinition>,
}

/// The built-in prices.
///
/// # Panics
///
/// Never: a test parses them.
pub fn built_in() -> Vec<PriceDefinition> {
    let file: File = toml::from_str(BUILT_IN).expect("the built-in prices parse");
    file.prices
}

/// Writes the built-in prices, replacing what an earlier release wrote for
/// the same model and moment, under the id it was given then. A price that
/// did not change is not written again, so a restart logs nothing.
pub async fn install(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut transaction = db::begin_change(pool, "prices.install", None).await?;
    for price in built_in() {
        upsert(&mut transaction, Uuid::new_v4(), "built_in", &price, true).await?;
    }
    transaction.commit().await
}

async fn upsert(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    origin: &str,
    price: &PriceDefinition,
    replace: bool,
) -> Result<Uuid, sqlx::Error> {
    let conflict = if replace {
        "ON CONFLICT (model, valid_from, origin) DO UPDATE SET
             input_per_mtok = EXCLUDED.input_per_mtok,
             output_per_mtok = EXCLUDED.output_per_mtok,
             cache_read_per_mtok = EXCLUDED.cache_read_per_mtok,
             cache_write_per_mtok = EXCLUDED.cache_write_per_mtok
         WHERE (prices.input_per_mtok, prices.output_per_mtok, prices.cache_read_per_mtok,
                prices.cache_write_per_mtok)
               IS DISTINCT FROM
               (EXCLUDED.input_per_mtok, EXCLUDED.output_per_mtok,
                EXCLUDED.cache_read_per_mtok, EXCLUDED.cache_write_per_mtok)"
    } else {
        "ON CONFLICT (model, valid_from, origin) DO NOTHING"
    };
    let inserted: Option<Uuid> = sqlx::query_scalar(&format!(
        "INSERT INTO prices
             (price_id, model, valid_from, origin, input_per_mtok, output_per_mtok,
              cache_read_per_mtok, cache_write_per_mtok)
         VALUES ($1, $2, $3, $4, $5::float8::numeric, $6::float8::numeric,
                 $7::float8::numeric, $8::float8::numeric)
         {conflict}
         RETURNING price_id"
    ))
    .bind(id)
    .bind(&price.model)
    .bind(price.valid_from)
    .bind(origin)
    .bind(price.input_per_mtok)
    .bind(price.output_per_mtok)
    .bind(price.cache_read_per_mtok)
    .bind(price.cache_write_per_mtok)
    .fetch_optional(&mut **transaction)
    .await?;
    match inserted {
        Some(id) => Ok(id),
        None => {
            sqlx::query_scalar(
                "SELECT price_id FROM prices WHERE model = $1 AND valid_from = $2 AND origin = $3",
            )
            .bind(&price.model)
            .bind(price.valid_from)
            .bind(origin)
            .fetch_one(&mut **transaction)
            .await
        }
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    price_id: Uuid,
    origin: String,
    model: String,
    valid_from: chrono::DateTime<chrono::Utc>,
    input_per_mtok: f64,
    output_per_mtok: f64,
    cache_read_per_mtok: f64,
    cache_write_per_mtok: f64,
}

impl From<Row> for Price {
    fn from(row: Row) -> Self {
        Self {
            id: row.price_id,
            origin: if row.origin == "defined" {
                PriceOrigin::Defined
            } else {
                PriceOrigin::BuiltIn
            },
            definition: PriceDefinition {
                model: row.model,
                valid_from: row.valid_from,
                input_per_mtok: row.input_per_mtok,
                output_per_mtok: row.output_per_mtok,
                cache_read_per_mtok: row.cache_read_per_mtok,
                cache_write_per_mtok: row.cache_write_per_mtok,
            },
        }
    }
}

const SELECT: &str = "SELECT price_id, origin, model, valid_from,
        input_per_mtok::float8 AS input_per_mtok, output_per_mtok::float8 AS output_per_mtok,
        cache_read_per_mtok::float8 AS cache_read_per_mtok,
        cache_write_per_mtok::float8 AS cache_write_per_mtok
    FROM prices";

/// Every price, by model, then from when, built-in first.
pub async fn list(pool: &PgPool) -> Result<PriceList, AnalyticsError> {
    let rows: Vec<Row> = sqlx::query_as(&format!("{SELECT} ORDER BY model, valid_from, origin"))
        .fetch_all(pool)
        .await?;
    Ok(PriceList {
        prices: rows.into_iter().map(Price::from).collect(),
    })
}

/// Records `price`. Defining the same price again answers the recorded one;
/// a different price for the same model and moment is a conflict, since
/// usage may already be costed with it.
pub async fn define(
    pool: &PgPool,
    actor: &str,
    price: PriceDefinition,
) -> Result<Price, AnalyticsError> {
    validate_price(&price)?;
    let mut transaction = db::begin_change(pool, "prices.define", Some(actor)).await?;
    let id = upsert(&mut transaction, Uuid::new_v4(), "defined", &price, false).await?;
    let row: Row = sqlx::query_as(&format!("{SELECT} WHERE price_id = $1"))
        .bind(id)
        .fetch_one(&mut *transaction)
        .await?;
    transaction.commit().await?;
    let recorded = Price::from(row);
    // NUMERIC(14, 6) keeps six decimals.
    let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let mine = &recorded.definition;
    if !(same(mine.input_per_mtok, price.input_per_mtok)
        && same(mine.output_per_mtok, price.output_per_mtok)
        && same(mine.cache_read_per_mtok, price.cache_read_per_mtok)
        && same(mine.cache_write_per_mtok, price.cache_write_per_mtok))
    {
        return Err(AnalyticsError::Conflict(format!(
            "{} already has another price from {}; define one from a later moment",
            price.model, price.valid_from
        )));
    }
    Ok(recorded)
}

#[cfg(test)]
mod tests {
    use magentos_contracts::validate_price;

    #[test]
    fn the_built_in_prices_are_sound_and_one_per_model_and_moment() {
        let prices = super::built_in();
        let mut seen = std::collections::BTreeSet::new();
        for price in &prices {
            validate_price(price).unwrap();
            assert!(
                seen.insert((price.model.clone(), price.valid_from)),
                "{}",
                price.model
            );
        }
        assert!(seen.iter().any(|(model, _)| model == "claude-opus-5-5"));
    }
}
