//! Slice 13 (#87): tokenized stocks / RWA premium vs the CoinGecko derivatives index.
//! The app swaps in the Phoenix index where it has one, and decides market hours.

use std::collections::HashMap;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use desk_model::{PoolInfo, RefSource, RwaQuote};
use serde::Deserialize;

use super::{Cg, Reply, cached, on};
use crate::coingecko::dto::{Derivative, Pool, PoolsDoc};
use crate::coingecko::limit::Class;
use crate::coingecko::pools;

struct Asset {
    rwa_id: &'static str,
    name: &'static str,
    asset_type: &'static str,
    issuer: &'static str,
    mint: &'static str,
    token_symbol: &'static str,
}

const fn asset(
    rwa_id: &'static str,
    name: &'static str,
    asset_type: &'static str,
    issuer: &'static str,
    mint: &'static str,
    token_symbol: &'static str,
) -> Asset {
    Asset {
        rwa_id,
        name,
        asset_type,
        issuer,
        mint,
        token_symbol,
    }
}

/// Solana mints from CoinGecko `platforms.solana`; the Tesla rows are three issuers of one stock.
const ASSETS: [Asset; 5] = [
    asset(
        "tesla",
        "Tesla",
        "stock",
        "xStocks",
        "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB",
        "TSLAx",
    ),
    asset(
        "tesla",
        "Tesla",
        "stock",
        "Ondo",
        "KeGv7bsfR4MheC1CkmnAVceoApjrkvBhHYjWb67ondo",
        "TSLAon",
    ),
    asset(
        "tesla",
        "Tesla",
        "stock",
        "Backpack",
        "TSLAqBbv4CNCnzWFeB7LmydAyEiNMJtve7DYKLpdK4S",
        "TSLA",
    ),
    asset(
        "nvidia",
        "NVIDIA",
        "stock",
        "xStocks",
        "Xsc9qvGR1efVDFGLrVsmkzv3qi45LTBjeUKSPmx9qEh",
        "NVDAx",
    ),
    asset(
        "gold",
        "Gold",
        "commodity",
        "Tether",
        "AymATz4TCL9sWNEEV9Kvyz45CHVhDZ6kUgjTJPzLpU9P",
        "XAUt0",
    ),
];

#[derive(Deserialize)]
struct TokensDoc {
    #[serde(default)]
    included: Vec<Pool>,
}

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/rwa", get(rwa))
}

/// 2 credits per `REPLY_TTL` (tokens + derivatives), shared by every widget.
async fn rwa(State(cg): State<Cg>) -> Reply {
    let cg = on(&cg)?;
    let fetch = async {
        let mints = ASSETS.map(|a| a.mint).join(",");
        let path = ["onchain", "networks", "solana", "tokens", "multi", &mints];
        let query = [("include", "top_pools".to_owned())];
        let (tokens, deriv) = tokio::join!(
            cg.client
                .get::<TokensDoc>(&path, &query, Class::Interactive),
            cg.client
                .get::<Vec<Derivative>>(&["derivatives"], &[], Class::Interactive)
        );
        let pools = pools::infos(PoolsDoc {
            data: tokens?.included,
            included: vec![],
        });
        // the index is only a fallback reference; token prices still show without it
        let deriv = deriv.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "rwa: derivatives index unavailable");
            vec![]
        });
        Ok(quotes(&pools, &index(&deriv)))
    };
    cached(cg, "rwa".into(), fetch).await
}

/// First CoinGecko index price per `rwa_id`.
fn index(deriv: &[Derivative]) -> HashMap<&str, f64> {
    let mut out = HashMap::new();
    for d in deriv {
        if let (Some(id), Some(px)) = (d.rwa_id.as_deref(), d.index) {
            out.entry(id).or_insert(px);
        }
    }
    out
}

fn quotes(pools: &[PoolInfo], index: &HashMap<&str, f64>) -> Vec<RwaQuote> {
    ASSETS
        .iter()
        .map(|a| {
            let mine: Vec<PoolInfo> = pools
                .iter()
                .filter(|p| p.base_mint == a.mint)
                .cloned()
                .collect();
            let main = pools::primary(&mine);
            let token = main.map(|p| p.price_usd);
            let reference = index.get(a.rwa_id).copied();
            RwaQuote {
                rwa_id: a.rwa_id.into(),
                name: a.name.into(),
                asset_type: a.asset_type.into(),
                mint: a.mint.into(),
                token_symbol: a.token_symbol.into(),
                issuer: Some(a.issuer.into()),
                token_price_usd: token,
                ref_price_usd: reference,
                ref_source: reference.map(|_| RefSource::CgIndex),
                premium: premium(token, reference),
                market_open: None,
                liquidity_usd: main.and_then(|p| p.reserve_usd),
                volume24h_usd: main.and_then(|p| p.volume24h_usd),
            }
        })
        .collect()
}

fn premium(token: Option<f64>, reference: Option<f64>) -> Option<f64> {
    let (token, reference) = (token?, reference?);
    (reference > 0.0).then(|| token / reference - 1.0)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    async fn with_tokens() -> (Fake, String) {
        let fake = Fake::start().await;
        let mints = ASSETS.map(|a| a.mint).join("%2C");
        let tokens = format!("/onchain/networks/solana/tokens/multi/{mints}");
        fake.reply(&tokens, [Upstream::fixture("rwa_tesla")]);
        (fake, tokens)
    }

    #[test]
    fn premium_is_token_over_ref_minus_one() {
        assert!((premium(Some(101.0), Some(100.0)).unwrap() - 0.01).abs() < 1e-12);
        assert_eq!(premium(Some(101.0), None), None);
        assert_eq!(premium(None, Some(100.0)), None);
        assert_eq!(premium(Some(1.0), Some(0.0)), None);
    }

    #[tokio::test]
    async fn tesla_has_three_solana_mints_priced_against_the_index() {
        let (fake, tokens) = with_tokens().await;
        fake.reply(
            "/derivatives",
            [Upstream::ok(json!([
                {"market": "X", "symbol": "TSLAUSDT", "contract_type": "perpetual",
                 "rwa_id": "tesla", "price": "350", "index": 350.0},
                {"market": "Y", "symbol": "TSLA-USDT", "contract_type": "perpetual",
                 "rwa_id": "tesla", "price": "351", "index": 351.0}
            ]))],
        );
        let url = serve(Some(cg(&fake.url))).await;

        for _ in 0..2 {
            let (status, body) = get_json(&format!("{url}/v1/cg/rwa")).await;
            assert_eq!(status, 200, "{body}");
            let tesla: Vec<&serde_json::Value> = body
                .as_array()
                .unwrap()
                .iter()
                .filter(|q| q["rwaId"] == "tesla")
                .collect();
            assert_eq!(tesla.len(), 3);
            let x = tesla[0];
            assert_eq!(
                (x["issuer"].as_str(), x["refSource"].as_str()),
                (Some("xStocks"), Some("cg_index"))
            );
            let (token, reference) = (x["tokenPriceUsd"].as_f64().unwrap(), 350.0);
            assert!((x["premium"].as_f64().unwrap() - (token / reference - 1.0)).abs() < 1e-12);
            // Ondo mint has no priced pool: no premium, still listed
            assert!(tesla[1]["tokenPriceUsd"].is_null() && tesla[1]["premium"].is_null());
        }
        assert_eq!(fake.hits(&tokens), 1, "cached");
        assert!(fake.uris().iter().any(|u| u.contains("include=top_pools")));
    }

    #[tokio::test]
    async fn missing_index_leaves_premium_empty() {
        let (fake, _) = with_tokens().await;
        fake.reply("/derivatives", [Upstream::status(404, json!({}))]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, body) = get_json(&format!("{url}/v1/cg/rwa")).await;
        assert_eq!(status, 200, "{body}");
        let x = &body[0];
        assert!(x["tokenPriceUsd"].as_f64().unwrap() > 0.0);
        assert!(x["refPriceUsd"].is_null() && x["premium"].is_null());
    }
}
