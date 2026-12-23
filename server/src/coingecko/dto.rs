//! Raw CoinGecko JSON shapes the foundation reads. Slice-only shapes live in their route files.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, de};

pub type PoolsDoc = Doc<Vec<Pool>>;
pub type TokenDoc = Doc<Resource<TokenAttrs>>;
pub type OhlcvDoc = Doc<Resource<OhlcvAttrs>>;
pub type WalletBalancesDoc = Doc<Resource<WalletBalancesAttrs>>;
pub type WalletPnlDoc = Doc<Resource<WalletPnlAttrs>>;
pub type TradesDoc = Doc<Vec<Resource<TradeAttrs>>>;

/// JSON:API envelope used by every `/onchain` endpoint.
#[derive(Debug, Deserialize)]
pub struct Doc<T> {
    pub data: T,
    #[serde(default)]
    pub included: Vec<Included>,
}

#[derive(Debug, Deserialize)]
pub struct Resource<A> {
    pub id: String,
    pub attributes: A,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Included {
    Token(Box<Resource<TokenAttrs>>),
    Dex(Resource<DexAttrs>),
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
pub struct Pool {
    pub id: String,
    pub attributes: PoolAttrs,
    pub relationships: PoolLinks,
}

#[derive(Debug, Deserialize)]
pub struct PoolLinks {
    pub base_token: Link,
    pub quote_token: Link,
    pub dex: Link,
}

#[derive(Debug, Deserialize)]
pub struct Link {
    pub data: LinkTarget,
}

#[derive(Debug, Deserialize)]
pub struct LinkTarget {
    pub id: String,
}

/// Window maps (`m5` … `h24`) are keyed as CoinGecko sends them.
#[derive(Debug, Deserialize)]
pub struct PoolAttrs {
    pub address: String,
    pub name: String,
    pub pool_created_at: Option<String>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub base_token_price_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub fdv_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub reserve_in_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub pool_fee_percentage: Option<f64>,
    #[serde(default)]
    pub price_change_percentage: HashMap<String, Num>,
    #[serde(default)]
    pub volume_usd: HashMap<String, Num>,
    #[serde(default)]
    pub transactions: HashMap<String, Txns>,
    /// Only with `include_volume_breakdown=true`.
    #[serde(default)]
    pub buy_volume_usd: HashMap<String, Num>,
    #[serde(default)]
    pub sell_volume_usd: HashMap<String, Num>,
}

#[derive(Debug, Deserialize)]
pub struct Num(#[serde(deserialize_with = "de_f64_str")] pub Option<f64>);

#[derive(Debug, Deserialize)]
pub struct Txns {
    pub buys: u64,
    pub sells: u64,
    #[serde(default)]
    pub buyers: u64,
    #[serde(default)]
    pub sellers: u64,
}

#[derive(Debug, Deserialize)]
pub struct DexAttrs {
    pub name: String,
}

/// Shared by `/tokens/{mint}`, `/tokens/{mint}/info` and included tokens; each fills a subset.
#[derive(Debug, Deserialize)]
pub struct TokenAttrs {
    pub address: String,
    pub name: String,
    pub symbol: String,
    pub decimals: Option<u8>,
    pub image_url: Option<String>,
    pub coingecko_coin_id: Option<String>,
    pub launchpad_details: Option<LaunchpadDetails>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub price_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub fdv_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub market_cap_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub total_reserve_in_usd: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct LaunchpadDetails {
    #[serde(default, deserialize_with = "de_f64_str")]
    pub graduation_percentage: Option<f64>,
    pub completed: bool,
    pub completed_at: Option<String>,
    pub migrated_destination_pool_address: Option<String>,
}

/// Rows are `[unix_secs, open, high, low, close, volume]`, newest first.
#[derive(Debug, Deserialize)]
pub struct OhlcvAttrs {
    pub ohlcv_list: Vec<[f64; 6]>,
}

/// One pool trade; `kind` is the taker side, the base token is `to` on a buy, `from` on a sell.
#[derive(Debug, Deserialize)]
pub struct TradeAttrs {
    pub tx_hash: String,
    pub tx_from_address: String,
    pub kind: String,
    pub block_timestamp: String,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub from_token_amount: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub to_token_amount: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub price_from_in_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub price_to_in_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub volume_in_usd: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct WalletBalancesAttrs {
    #[serde(default, deserialize_with = "de_f64_str")]
    pub total_value_usd: Option<f64>,
    pub balances: Vec<Balance>,
}

#[derive(Debug, Deserialize)]
pub struct Balance {
    pub network: String,
    pub address: String,
    pub token_type: String,
    pub name: String,
    pub symbol: String,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub balance: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub price_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub value_usd: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct WalletPnlAttrs {
    pub wallet_address: String,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub total_realized_pnl_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub total_unrealized_pnl_usd: Option<f64>,
    pub token_stats: Vec<TokenPnl>,
}

#[derive(Debug, Deserialize)]
pub struct TokenPnl {
    pub network: String,
    pub address: String,
    pub symbol: String,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub realized_pnl_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub unrealized_pnl_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub average_buy_price_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub average_sell_price_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub total_buy_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub total_sell_usd: Option<f64>,
    pub total_buy_count: u64,
    pub total_sell_count: u64,
}

/// `/key`: the account's rate limit and this month's credit use.
#[derive(Debug, Deserialize)]
pub struct KeyInfo {
    pub rate_limit_request_per_minute: u32,
    pub current_total_monthly_calls: u64,
    pub current_remaining_monthly_calls: u64,
}

#[derive(Debug, Deserialize)]
pub struct Coin {
    pub id: String,
    pub symbol: String,
    pub name: String,
    #[serde(default)]
    pub image: CoinImage,
    /// Platform id → contract address; CoinGecko sends `""` or null for unknown ones.
    #[serde(default)]
    pub platforms: HashMap<String, Option<String>>,
}

#[derive(Debug, Default, Deserialize)]
pub struct CoinImage {
    pub large: Option<String>,
}

/// One `/derivatives` row; `price` arrives as a string, the other numbers as numbers.
#[derive(Debug, Deserialize)]
pub struct Derivative {
    pub market: String,
    pub symbol: String,
    pub contract_type: String,
    pub coin_id: Option<String>,
    pub rwa_id: Option<String>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub price: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub index: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub basis: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub funding_rate: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub open_interest: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    pub volume_24h: Option<f64>,
    pub last_traded_at: Option<i64>,
}

/// CoinGecko sends many decimals as strings (and some as numbers); null stays `None`.
pub(super) fn de_f64_str<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Num(f64),
        Str(String),
    }
    match Option::<Raw>::deserialize(d)? {
        None => Ok(None),
        Some(Raw::Num(n)) => Ok(Some(n)),
        Some(Raw::Str(s)) => s.parse().map(Some).map_err(de::Error::custom),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde_json::Value;
    use std::path::PathBuf;

    const FARTCOIN: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";

    fn fixtures_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cg")
    }

    pub fn fixture<T: DeserializeOwned>(name: &str) -> T {
        let path = fixtures_dir().join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path).unwrap();
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn assert_pools(name: &str) -> PoolsDoc {
        let doc: PoolsDoc = fixture(name);
        assert!(!doc.data.is_empty(), "{name} has no pools");
        for pool in &doc.data {
            assert!(pool.id.starts_with("solana_"), "{name}: {}", pool.id);
            assert!(pool.attributes.base_token_price_usd.is_some(), "{name}");
            assert!(pool.attributes.transactions.contains_key("h24"), "{name}");
        }
        doc
    }

    #[test]
    fn parses_token_launchpad() {
        let doc: TokenDoc = fixture("token_launchpad");
        assert_eq!(doc.data.attributes.symbol, "EST");
        assert!(doc.data.attributes.launchpad_details.is_some());
    }

    #[test]
    fn parses_token_fartcoin() {
        let token = fixture::<TokenDoc>("token_fartcoin").data.attributes;
        assert_eq!(token.address, FARTCOIN);
        assert_eq!(token.coingecko_coin_id.as_deref(), Some("fartcoin"));
        assert!(token.launchpad_details.is_none());
    }

    #[test]
    fn parses_pools_list() {
        let doc = assert_pools("pools_list");
        assert_eq!(doc.data[0].relationships.dex.data.id, "pump-fun");
    }

    #[test]
    fn parses_megafilter() {
        let doc = assert_pools("megafilter");
        assert!(doc.included.iter().any(|i| matches!(i, Included::Token(_))));
    }

    #[test]
    fn parses_search_pools() {
        assert_pools("search_pools");
    }

    #[test]
    fn parses_token_pools() {
        let doc = assert_pools("token_pools");
        assert_eq!(
            doc.data[0].relationships.base_token.data.id,
            format!("solana_{FARTCOIN}")
        );
    }

    #[test]
    fn parses_pools_top() {
        assert_pools("pools_top");
    }

    #[test]
    fn parses_pools_multi() {
        let doc = assert_pools("pools_multi");
        let dex = doc.included.iter().find_map(|i| match i {
            Included::Dex(dex) => Some(dex),
            _ => None,
        });
        assert_eq!(dex.unwrap().attributes.name, "Raydium");
        let h24 = &doc.data[0].attributes.volume_usd["h24"];
        assert!(h24.0.unwrap() > 0.0);
    }

    #[test]
    fn parses_ohlcv_minute() {
        let doc: OhlcvDoc = fixture("ohlcv_minute");
        let bars = &doc.data.attributes.ohlcv_list;
        assert_eq!(bars.len(), 5);
        assert_eq!(bars[0][0], 1_729_299_960.0);
    }

    #[test]
    fn parses_ohlcv_dead() {
        let doc: OhlcvDoc = fixture("ohlcv_dead");
        assert!(doc.data.attributes.ohlcv_list[0][1] < 1e-5);
    }

    #[test]
    fn parses_wallet_balances() {
        let wallet = fixture::<WalletBalancesDoc>("wallet_balances")
            .data
            .attributes;
        assert!(wallet.total_value_usd.is_some());
        let native = wallet.balances.iter().find(|b| b.token_type == "native");
        assert_eq!(native.unwrap().symbol, "SOL");
    }

    #[test]
    fn parses_wallet_pnl() {
        let pnl = fixture::<WalletPnlDoc>("wallet_pnl").data.attributes;
        assert!(pnl.total_realized_pnl_usd.is_some());
        let token = &pnl.token_stats[0];
        assert_eq!(token.address, FARTCOIN);
        assert!(token.unrealized_pnl_usd.is_none());
        assert!(token.total_buy_count > 0);
    }

    #[test]
    fn parses_derivatives() {
        let rows: Vec<Derivative> = fixture("derivatives");
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| r.contract_type == "perpetual"));
    }

    #[test]
    fn parses_key() {
        let key: KeyInfo = fixture("key");
        assert!(key.rate_limit_request_per_minute > 0);
        assert!(key.current_total_monthly_calls > 0);
    }

    #[test]
    fn parses_coin() {
        let coin: Coin = fixture("coin");
        assert_eq!(coin.id, "fartcoin");
        assert_eq!(coin.platforms["solana"].as_deref(), Some(FARTCOIN));
        assert!(coin.image.large.is_some());
    }

    #[test]
    fn derivatives_price_is_string_parsed_to_f64() {
        let row: Derivative = serde_json::from_value(serde_json::json!({
            "market": "Binance (Futures)", "symbol": "BTCUSDT", "contract_type": "perpetual",
            "price": "49495.59", "funding_rate": 0.002572, "index": null
        }))
        .unwrap();
        assert_eq!(row.price, Some(49495.59));
        assert_eq!(row.funding_rate, Some(0.002572));
        assert_eq!(row.index, None);
        let bad = serde_json::json!({ "market": "m", "symbol": "s", "contract_type": "perpetual", "price": "abc" });
        assert!(serde_json::from_value::<Derivative>(bad).is_err());
    }

    #[test]
    fn launchpad_details_parse() {
        let doc: TokenDoc = fixture("token_launchpad");
        let pad = doc.data.attributes.launchpad_details.unwrap();
        assert_eq!(pad.graduation_percentage, Some(0.0));
        assert!(!pad.completed);
        assert!(pad.completed_at.is_none());
        assert!(pad.migrated_destination_pool_address.is_none());
    }

    #[test]
    fn fixtures_have_no_secrets() {
        let key = std::env::var("CG_API_KEY").ok().filter(|k| !k.is_empty());
        let mut scanned = 0;
        for entry in std::fs::read_dir(fixtures_dir()).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                serde_json::from_str::<Value>(&text).is_ok(),
                "{name} is not JSON"
            );
            for needle in ["cg_pro", "CG_API_KEY", "x-cg"] {
                assert!(!text.contains(needle), "{name} contains {needle}");
            }
            if let Some(key) = &key {
                assert!(!text.contains(key.as_str()), "{name} contains the API key");
            }
            scanned += 1;
        }
        assert!(scanned >= 15, "only {scanned} fixtures");
    }
}
