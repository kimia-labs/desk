//! Postgres access for candles. Plain SQL, no compile-time DB needed.

use desk_model::Candle;
use sqlx::PgPool;

pub type Key = (String, String, i64);

pub async fn connect(url: &str) -> Result<PgPool, sqlx::Error> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

pub async fn range(
    pool: &PgPool,
    market_id: &str,
    interval: &str,
    from: i64,
    to: i64,
) -> Result<Vec<Candle>, sqlx::Error> {
    let rows: Vec<(i64, f64, f64, f64, f64, f64)> = sqlx::query_as(
        "SELECT time, open, high, low, close, volume FROM candles \
         WHERE market_id = $1 AND interval = $2 AND time BETWEEN $3 AND $4 ORDER BY time",
    )
    .bind(market_id)
    .bind(interval)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(time, open, high, low, close, volume)| Candle {
            time,
            open,
            high,
            low,
            close,
            volume,
        })
        .collect())
}

/// Insert or overwrite bars in one statement.
pub async fn upsert(pool: &PgPool, bars: &[(Key, Candle)]) -> Result<(), sqlx::Error> {
    if bars.is_empty() {
        return Ok(());
    }
    let col = |f: fn(&(Key, Candle)) -> f64| bars.iter().map(f).collect::<Vec<f64>>();
    sqlx::query(
        "INSERT INTO candles (market_id, interval, time, open, high, low, close, volume) \
         SELECT * FROM UNNEST($1::text[], $2::text[], $3::bigint[], \
                              $4::float8[], $5::float8[], $6::float8[], $7::float8[], $8::float8[]) \
         ON CONFLICT (market_id, interval, time) DO UPDATE SET \
           open = EXCLUDED.open, high = EXCLUDED.high, low = EXCLUDED.low, \
           close = EXCLUDED.close, volume = EXCLUDED.volume",
    )
    .bind(bars.iter().map(|((m, _, _), _)| m.clone()).collect::<Vec<_>>())
    .bind(bars.iter().map(|((_, i, _), _)| i.clone()).collect::<Vec<_>>())
    .bind(bars.iter().map(|((_, _, t), _)| *t).collect::<Vec<_>>())
    .bind(col(|(_, c)| c.open))
    .bind(col(|(_, c)| c.high))
    .bind(col(|(_, c)| c.low))
    .bind(col(|(_, c)| c.close))
    .bind(col(|(_, c)| c.volume))
    .execute(pool)
    .await?;
    Ok(())
}
