//! Pool OHLCV: Desk interval → CoinGecko timeframe, paging back from `to`, graduation stitching.

use desk_model::{Candle, Error, LaunchpadState, Result};

use super::client::CgClient;
use super::dto::OhlcvDoc;
use super::limit::Class;

/// CoinGecko's per-call cap.
const PAGE: usize = 1000;

fn timeframe(interval: &str) -> Option<(&'static str, u32)> {
    Some(match interval {
        "1s" => ("second", 1),
        "1m" => ("minute", 1),
        "5m" => ("minute", 5),
        "15m" => ("minute", 15),
        "1h" => ("hour", 1),
        "4h" => ("hour", 4),
        "1d" => ("day", 1),
        _ => return None,
    })
}

/// Bars in `[from, to]` (unix seconds), oldest first. Dead pools just return fewer pages.
pub async fn pool_candles(
    cg: &CgClient,
    pool: &str,
    interval: &str,
    from: i64,
    to: i64,
    class: Class,
) -> Result<Vec<Candle>> {
    let (frame, aggregate) = timeframe(interval).ok_or_else(|| Error::Rejected {
        code: "bad_interval".into(),
        message: format!("interval {interval} not available for pools"),
    })?;
    let path = [
        "onchain", "networks", "solana", "pools", pool, "ohlcv", frame,
    ];
    let mut bars = Vec::new();
    let mut before = to;
    loop {
        let query = [
            ("aggregate", aggregate.to_string()),
            ("before_timestamp", before.to_string()),
            ("limit", PAGE.to_string()),
            ("currency", "usd".to_owned()),
        ];
        let doc: OhlcvDoc = cg.get(&path, &query, class).await?;
        let rows = doc.data.attributes.ohlcv_list;
        let oldest = rows.iter().map(|r| r[0] as i64).min();
        let full = rows.len() == PAGE;
        bars.extend(
            rows.iter()
                .map(candle)
                .filter(|c| (from..=to).contains(&c.time)),
        );
        match oldest {
            // before_timestamp includes the bar containing it, so step one second past the oldest
            Some(t) if full && t > from => before = t - 1,
            _ => break,
        }
    }
    bars.sort_by_key(|c| c.time);
    bars.dedup_by_key(|c| c.time);
    Ok(bars)
}

/// A token's bars: the curve before graduation, the migrated pool after; else `pool` alone.
pub async fn token_candles(
    cg: &CgClient,
    pool: &str,
    launchpad: Option<&LaunchpadState>,
    interval: &str,
    from: i64,
    to: i64,
    class: Class,
) -> Result<Vec<Candle>> {
    let graduated = launchpad.and_then(|l| {
        Some((
            l.curve_pool.as_deref()?,
            l.migrated_pool.as_deref()?,
            l.completed_at?,
        ))
    });
    let Some((curve, migrated, cut)) = graduated else {
        return pool_candles(cg, pool, interval, from, to, class).await;
    };
    let before = if from < cut {
        pool_candles(cg, curve, interval, from, to.min(cut - 1), class).await?
    } else {
        vec![]
    };
    let after = if to >= cut {
        pool_candles(cg, migrated, interval, from.max(cut), to, class).await?
    } else {
        vec![]
    };
    Ok(stitch(before, after, cut))
}

/// Curve bars before `cut`, migrated-pool bars from `cut` on.
fn stitch(curve: Vec<Candle>, migrated: Vec<Candle>, cut: i64) -> Vec<Candle> {
    curve
        .into_iter()
        .filter(|c| c.time < cut)
        .chain(migrated.into_iter().filter(|c| c.time >= cut))
        .collect()
}

fn candle(r: &[f64; 6]) -> Candle {
    Candle {
        time: r[0] as i64,
        open: r[1],
        high: r[2],
        low: r[3],
        close: r[4],
        volume: r[5],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::client::tests::client;
    use crate::coingecko::fake::{Fake, Reply};
    use serde_json::json;

    const POOL_PATH: &str = "/onchain/networks/solana/pools/P/ohlcv/minute";

    fn page(times: impl Iterator<Item = i64>) -> Reply {
        let rows: Vec<_> = times
            .map(|t| json!([t, 1.0, 2.0, 0.5, 1.5, 10.0]))
            .collect();
        Reply::ok(json!({ "data": { "id": "x", "attributes": { "ohlcv_list": rows } } }))
    }

    fn bar(time: i64) -> Candle {
        Candle {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    #[tokio::test]
    async fn pages_back_until_from() {
        let fake = Fake::start().await;
        let to = 3_000 * 60;
        let newest = (0..1000).map(|i| to - i * 60);
        let older = (1000..1500).map(|i| to - i * 60);
        fake.reply(POOL_PATH, [page(newest), page(older)]);
        let cg = client(&fake.url, "test");
        let bars = pool_candles(&cg, "P", "1m", to - 1_200 * 60, to, Class::Interactive)
            .await
            .unwrap();
        assert_eq!(fake.hits(POOL_PATH), 2);
        assert_eq!(bars.len(), 1_201);
        assert!(bars.windows(2).all(|w| w[0].time < w[1].time));
        let second = &fake.uris()[1];
        assert!(
            second.contains(&format!("before_timestamp={}", to - 999 * 60 - 1)),
            "{second}"
        );
    }

    #[tokio::test]
    async fn dead_pool_stops_on_short_page() {
        let fake = Fake::start().await;
        fake.reply(POOL_PATH, [page((0..5).map(|i| 600 - i * 60))]);
        let cg = client(&fake.url, "test");
        let bars = pool_candles(&cg, "P", "1m", 0, 1_000_000, Class::Interactive)
            .await
            .unwrap();
        assert_eq!((bars.len(), fake.hits(POOL_PATH)), (5, 1));
    }

    #[tokio::test]
    async fn rejects_unknown_interval() {
        let cg = client("http://127.0.0.1:9", "test");
        let err = pool_candles(&cg, "P", "3m", 0, 60, Class::Interactive)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Rejected { code, .. } if code == "bad_interval"));
    }

    #[test]
    fn stitch_cuts_at_graduation() {
        let curve = vec![bar(10), bar(20), bar(30)];
        let migrated = vec![bar(20), bar(30), bar(40)];
        let times: Vec<_> = stitch(curve, migrated, 30).iter().map(|c| c.time).collect();
        assert_eq!(times, [10, 20, 30, 40]);
    }
}
