//! REST reads behind the stream: trades for polled tapes, buy/sell windows for pool stats.

use std::collections::HashMap;

use desk_model::{OrderSide, PoolStats, PoolWindow, Result, Trade};

use crate::coingecko::client::CgClient;
use crate::coingecko::dto::{Num, Pool, PoolsDoc, TradeAttrs, TradesDoc};
use crate::coingecko::limit::Class;
use crate::coingecko::pools::unix_secs;
use crate::history::now_secs;

const WINDOWS: [&str; 6] = ["m5", "m15", "m30", "h1", "h6", "h24"];

/// The pool's latest trades, oldest first.
pub async fn trades(cg: &CgClient, pool: &str) -> Result<Vec<Trade>> {
    let path = ["onchain", "networks", "solana", "pools", pool, "trades"];
    let doc: TradesDoc = cg.get(&path, &[], Class::System).await?;
    let mut out: Vec<Trade> = doc
        .data
        .iter()
        .filter_map(|r| trade(&r.attributes))
        .collect();
    out.sort_by_key(|t| t.time);
    Ok(out)
}

/// Up to 50 pools in one call.
pub async fn stats(cg: &CgClient, pools: &[&str]) -> Result<Vec<PoolStats>> {
    let joined = pools.join(",");
    let path = ["onchain", "networks", "solana", "pools", "multi", &joined];
    let query = [("include_volume_breakdown", "true".to_owned())];
    let doc: PoolsDoc = cg.get(&path, &query, Class::System).await?;
    let at = now_secs();
    Ok(doc.data.iter().map(|p| pool_stats(p, at)).collect())
}

pub(crate) fn trade(a: &TradeAttrs) -> Option<Trade> {
    let (side, size, price) = match a.kind.as_str() {
        "buy" => (OrderSide::Buy, a.to_token_amount?, a.price_to_in_usd?),
        "sell" => (OrderSide::Sell, a.from_token_amount?, a.price_from_in_usd?),
        _ => return None,
    };
    Some(Trade {
        price,
        size,
        side,
        time: unix_secs(&a.block_timestamp)? * 1000,
        liquidation: false,
        usd: a.volume_in_usd,
        trader: Some(a.tx_from_address.clone()),
        tx: Some(a.tx_hash.clone()),
    })
}

fn pool_stats(p: &Pool, at: i64) -> PoolStats {
    let a = &p.attributes;
    let usd = |m: &HashMap<String, Num>, w: &str| m.get(w).and_then(|n| n.0).unwrap_or(0.0);
    let windows = WINDOWS
        .iter()
        .filter_map(|&w| {
            let t = a.transactions.get(w)?;
            let n = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
            Some(PoolWindow {
                window: w.into(),
                buys: n(t.buys),
                sells: n(t.sells),
                buyers: n(t.buyers),
                sellers: n(t.sellers),
                buy_usd: usd(&a.buy_volume_usd, w),
                sell_usd: usd(&a.sell_volume_usd, w),
            })
        })
        .collect();
    PoolStats {
        pool: a.address.clone(),
        windows,
        at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;

    #[test]
    fn trades_take_the_base_leg() {
        let doc: TradesDoc = fixture("pool_trades");
        let trades: Vec<_> = doc
            .data
            .iter()
            .filter_map(|r| trade(&r.attributes))
            .collect();
        let sell = trades.iter().find(|t| t.side == OrderSide::Sell).unwrap();
        let buy = trades.iter().find(|t| t.side == OrderSide::Buy).unwrap();
        assert!(sell.price > 10.0 && buy.price > 10.0, "SOL price, not USDC");
        assert!(sell.time > 1_700_000_000_000, "unix ms");
        assert!(sell.tx.is_some() && sell.trader.is_some());
    }

    #[test]
    fn stats_carry_buy_and_sell_usd() {
        let doc: PoolsDoc = fixture("pools_volume");
        let stats = pool_stats(&doc.data[0], 7);
        assert_eq!(stats.windows.len(), 6);
        let m5 = &stats.windows[0];
        assert_eq!(m5.window, "m5");
        assert!(m5.buys > 0 && m5.buy_usd > 0.0 && m5.sell_usd > 0.0);
    }
}
