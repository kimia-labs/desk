//! `ServerSpot`: spot tokens from desk-server, for backtests. Data only, never orders.

use std::sync::RwLock;
use std::time::Duration;

use async_trait::async_trait;
use desk_model::{
    Book, Candle, CohortPools, Error, Event, Market, OrderRequest, OrderResult, PoolInfo, Pubkey,
    Result, Signer, Subscription, Ticker, TokenOverview, Venue, VenueAccount, VenueId,
};
use reqwest::header::{HeaderMap, HeaderValue};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::{mpsc, watch};

static URL: RwLock<String> = RwLock::new(String::new());
const TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_RETRY_MS: u64 = 1_000;

pub fn set_url(url: String) {
    *URL.write().unwrap_or_else(|e| e.into_inner()) = url.trim_end_matches('/').to_owned();
}

pub struct ServerSpot {
    http: reqwest::Client,
    base: String,
}

#[derive(Deserialize)]
struct Page {
    rows: Vec<Candle>,
    next: Option<i64>,
}

#[derive(Deserialize)]
struct ErrorBody {
    message: String,
    #[serde(rename = "retryAfterMs")]
    retry_after_ms: Option<u64>,
}

impl ServerSpot {
    /// At the URL the app last sent with `set_server_url`.
    pub fn current() -> Result<Self> {
        let base = URL.read().unwrap_or_else(|e| e.into_inner()).clone();
        if base.is_empty() {
            return Err(unsupported("spot data without a desk-server URL"));
        }
        Self::new(base)
    }

    fn new(base: String) -> Result<Self> {
        let headers = HeaderMap::from_iter([
            (
                "x-desk-client".parse().unwrap(),
                HeaderValue::from_static("desk"),
            ),
            (
                "x-desk-prio".parse().unwrap(),
                HeaderValue::from_static("poll"),
            ),
        ]);
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| Error::Other(e.to_string()))?;
        Ok(Self { http, base })
    }

    pub async fn token(&self, mint: &str) -> Result<Market> {
        Pubkey::from_base58(mint)?;
        let t: TokenOverview = self.get(&format!("/v1/cg/tokens/{mint}"), &[]).await?;
        Ok(t.market)
    }

    /// Swap fee of the token's primary pool, when CoinGecko knows it.
    pub async fn pool_fee(&self, market: &Market) -> Result<Option<f64>> {
        let Some(pool) = &market.pool else {
            return Ok(None);
        };
        Pubkey::from_base58(pool)?;
        let p: PoolInfo = self.get(&format!("/v1/cg/pools/{pool}"), &[]).await?;
        Ok(p.fee_frac)
    }

    /// Recorded launches in `[from, to]` (unix s); empty `dexes` means every dex.
    pub async fn cohort(&self, from: i64, to: i64, dexes: &[String]) -> Result<CohortPools> {
        let (from, to, dexes) = (from.to_string(), to.to_string(), dexes.join(","));
        let mut query = vec![("from", from.as_str()), ("to", to.as_str())];
        if !dexes.is_empty() {
            query.push(("dexes", &dexes));
        }
        self.get("/v1/cg/cohort", &query).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let res = self
            .http
            .get(format!("{}{path}", self.base))
            .query(query)
            .send()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        let status = res.status();
        let body = res
            .bytes()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        if status.is_success() {
            return serde_json::from_slice(&body).map_err(|e| Error::Decode(e.to_string()));
        }
        let err: Option<ErrorBody> = serde_json::from_slice(&body).ok();
        if status.as_u16() == 429 {
            let wait = err.and_then(|e| e.retry_after_ms);
            return Err(Error::RateLimited {
                retry_after_ms: wait.unwrap_or(DEFAULT_RETRY_MS),
            });
        }
        Err(Error::Http {
            status: status.as_u16(),
            body: err.map_or_else(
                || String::from_utf8_lossy(&body).into_owned(),
                |e| e.message,
            ),
        })
    }
}

fn unsupported(what: &str) -> Error {
    Error::Rejected {
        code: "unsupported".into(),
        message: format!("{what} not available on solana (data venue)"),
    }
}

#[async_trait]
impl Venue for ServerSpot {
    fn id(&self) -> VenueId {
        VenueId::Solana
    }

    async fn markets(&self) -> Result<Vec<Market>> {
        self.get("/v1/markets", &[("venue", "solana")]).await
    }

    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Err(unsupported("tickers"))
    }

    async fn book(&self, _: &str) -> Result<Book> {
        Err(unsupported("order book"))
    }

    /// `symbol` is the mint. Follows the server's pages; a dead token just ends early.
    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        Pubkey::from_base58(symbol)?;
        let (mut out, mut from) = (vec![], from);
        let to = to.to_string();
        loop {
            let from_s = from.to_string();
            let query = [
                ("venue", "solana"),
                ("symbol", symbol),
                ("interval", interval),
                ("from", &from_s),
                ("to", &to),
            ];
            let page: Page = self.get("/v1/history/candles", &query).await?;
            out.extend(page.rows);
            match page.next {
                Some(next) if next > from => from = next,
                _ => return Ok(out),
            }
        }
    }

    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(unsupported("accounts"))
    }

    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Err(unsupported("streams"))
    }

    async fn place_order(&self, _: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        Err(unsupported("orders"))
    }

    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(unsupported("orders"))
    }

    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Err(unsupported("orders"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const MINT: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";

    /// Serves `replies` in order, one per connection; returns the base URL and request lines.
    async fn fake(replies: Vec<(u16, String)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = tokio::spawn(async move {
            let mut seen = vec![];
            for (status, body) in replies {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let headers = req.to_lowercase();
                assert!(headers.contains("x-desk-client: desk"));
                assert!(headers.contains("x-desk-prio: poll"));
                seen.push(req.lines().next().unwrap().to_owned());
                let res = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(res.as_bytes()).await.unwrap();
            }
            seen
        });
        (url, seen)
    }

    fn page(times: &[i64], next: Option<i64>) -> (u16, String) {
        let rows: Vec<_> = times
            .iter()
            .map(|t| serde_json::json!({"time": t, "open": 1, "high": 1, "low": 1, "close": 1, "volume": 1}))
            .collect();
        (
            200,
            serde_json::json!({ "rows": rows, "next": next }).to_string(),
        )
    }

    #[tokio::test]
    async fn candles_follow_pages_to_a_dead_tokens_last_bar() {
        let (url, seen) = fake(vec![page(&[0, 60], Some(120)), page(&[120], None)]).await;
        let spot = ServerSpot::new(url).unwrap();
        let bars = spot.candles(MINT, "1m", 0, 6_000).await.unwrap();
        assert_eq!(
            bars.iter().map(|c| c.time).collect::<Vec<_>>(),
            [0, 60, 120]
        );
        let seen = seen.await.unwrap();
        assert!(
            seen[0].contains("venue=solana") && seen[0].contains("from=0"),
            "{seen:?}"
        );
        assert!(
            seen[1].contains("from=120") && seen[1].contains("to=6000"),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn token_market_and_its_pool_fee() {
        let pool = "BWBHrYqfcjAh5dSiRwzPnY4656cApXVXmkeDmAfwBKQG";
        let token = serde_json::json!({ "priceUsd": 1.0, "market": {
            "id": format!("solana:{MINT}"), "venue": "solana", "kind": "spot", "symbol": MINT,
            "name": "FARTCOIN-SPOT", "decimals": 5, "tick": 0.00001, "pool": pool } });
        let info = serde_json::json!({ "address": pool, "dex": "meteora", "name": "F / SOL",
            "baseMint": MINT, "baseSymbol": "F", "quoteMint": "So1", "quoteSymbol": "SOL",
            "priceUsd": 1.0, "feeFrac": 0.002 });
        let (url, seen) = fake(vec![(200, token.to_string()), (200, info.to_string())]).await;
        let spot = ServerSpot::new(url).unwrap();
        let market = spot.token(MINT).await.unwrap();
        assert_eq!(market.name, "FARTCOIN-SPOT");
        assert_eq!(spot.pool_fee(&market).await.unwrap(), Some(0.002));
        assert!(seen.await.unwrap()[1].contains(&format!("/v1/cg/pools/{pool}")));
    }

    #[tokio::test]
    async fn cohort_asks_the_recorder_for_the_window() {
        let body = serde_json::json!({ "recordedSince": 5, "pools": [{ "mint": MINT,
            "pool": "P", "dex": "pump-fun", "createdAt": 10 }] });
        let (url, seen) = fake(vec![(200, body.to_string()), (200, body.to_string())]).await;
        let spot = ServerSpot::new(url).unwrap();
        let c = spot.cohort(10, 20, &[]).await.unwrap();
        assert_eq!((c.recorded_since, c.pools[0].created_at), (5, 10));
        spot.cohort(10, 20, &["a".into(), "b".into()])
            .await
            .unwrap();
        let seen = seen.await.unwrap();
        assert!(seen[0].contains("/v1/cg/cohort?from=10&to=20 "), "{seen:?}");
        assert!(seen[1].contains("dexes=a%2Cb"), "{seen:?}");
    }

    #[tokio::test]
    async fn too_many_requests_carries_the_servers_wait() {
        let body = r#"{"kind":"rate_limited","message":"slow","retryAfterMs":2500}"#;
        let (url, _) = fake(vec![(429, body.into())]).await;
        let err = ServerSpot::new(url)
            .unwrap()
            .candles(MINT, "1m", 0, 60)
            .await;
        assert!(
            matches!(
                err,
                Err(Error::RateLimited {
                    retry_after_ms: 2500
                })
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn non_mint_symbols_never_reach_the_server() {
        let spot = ServerSpot::new("http://127.0.0.1:9".into()).unwrap();
        assert!(matches!(
            spot.candles("../x", "1m", 0, 60).await,
            Err(Error::Decode(_))
        ));
        assert!(matches!(spot.token("../x").await, Err(Error::Decode(_))));
    }
}
