//! `solana`: a data venue over CoinGecko pools. Markets are the tokens opened so far; it never
//! takes orders (spot execution is Jupiter, in the app).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Error, Event, Market, OrderRequest, OrderResult, PoolInfo, Pubkey, Result,
    Signer, Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use tokio::sync::{mpsc, watch};

use super::limit::Class;
use super::{CoinGecko, candles, pools, valid};
use crate::cache::TtlCache;

/// One `pools/multi` call per 50 markets per refresh, inside the ticker poller's budget line.
const TICKERS_TTL: Duration = Duration::from_secs(15);
const MULTI_MAX: usize = 50;

pub struct SpotVenue {
    cg: Arc<CoinGecko>,
    tickers: TtlCache<(), Vec<Ticker>>,
}

impl SpotVenue {
    pub fn new(cg: Arc<CoinGecko>) -> Self {
        Self {
            cg,
            tickers: TtlCache::new(TICKERS_TTL),
        }
    }

    async fn fetch_tickers(&self) -> Result<Vec<Ticker>> {
        let markets = self.cg.markets();
        let by_pool: HashMap<&str, &Market> = markets
            .iter()
            .filter_map(|m| Some((m.pool.as_deref()?, m)))
            .collect();
        let addresses: Vec<&str> = by_pool.keys().copied().collect();
        let mut out = Vec::with_capacity(addresses.len());
        for chunk in addresses.chunks(MULTI_MAX) {
            for pool in pools::pools(&self.cg.client, chunk, Class::System).await? {
                if let Some(market) = by_pool.get(pool.address.as_str()) {
                    out.push(ticker(market, &pool));
                }
            }
        }
        Ok(out)
    }
}

fn ticker(market: &Market, pool: &PoolInfo) -> Ticker {
    Ticker {
        market_id: market.id.clone(),
        last: pool.price_usd,
        mark: None,
        change24h: pool.change24h.unwrap_or(0.0),
        high24h: None,
        low24h: None,
        volume24h: pool.volume24h_usd,
        open_interest_usd: None,
        funding_long: None,
        funding_short: None,
        index_price: None,
        next_funding_at: None,
        market_cap_usd: None,
        fdv_usd: pool.fdv_usd,
        liquidity_usd: pool.reserve_usd,
        updated_at: crate::history::now_secs() * 1000,
    }
}

fn unsupported(what: &str) -> Error {
    Error::Rejected {
        code: "unsupported".into(),
        message: format!("{what} not available on solana (data venue)"),
    }
}

#[async_trait]
impl Venue for SpotVenue {
    fn id(&self) -> VenueId {
        VenueId::Solana
    }

    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(self.cg.markets())
    }

    async fn tickers(&self) -> Result<Vec<Ticker>> {
        self.tickers.get_or_fetch((), || self.fetch_tickers()).await
    }

    async fn book(&self, _: &str) -> Result<Book> {
        Err(unsupported("order book"))
    }

    /// `symbol` is the mint; graduated launchpad tokens stitch curve and migrated pool.
    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        if !valid::address(symbol) {
            return Err(Error::Rejected {
                code: "bad_mint".into(),
                message: "symbol must be a token mint".into(),
            });
        }
        let token = self.cg.token(symbol, Class::Poll).await?;
        let pool = token.market.pool.as_deref().unwrap_or_default();
        let client = &self.cg.client;
        candles::token_candles(
            client,
            pool,
            token.launchpad.as_ref(),
            interval,
            from,
            to,
            Class::Poll,
        )
        .await
    }

    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(unsupported("accounts"))
    }

    /// Streams arrive with the stream planner; until then the hub has nothing to follow.
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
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
    use crate::coingecko::fake::{Fake, Reply};
    use crate::coingecko::tests::cg;

    const FARTCOIN: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";

    fn fixture(name: &str) -> Reply {
        let path = format!(
            "{}/tests/fixtures/cg/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        Reply::ok(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
    }

    #[tokio::test]
    async fn opened_token_becomes_market_with_ticker() {
        let fake = Fake::start().await;
        let token = format!("/onchain/networks/solana/tokens/{FARTCOIN}");
        fake.reply(&format!("{token}/info"), [fixture("token_fartcoin")]);
        fake.reply(&format!("{token}/pools"), [fixture("token_pools")]);
        let venue = SpotVenue::new(cg(&fake.url));
        assert!(venue.markets().await.unwrap().is_empty());
        assert!(venue.tickers().await.unwrap().is_empty());

        venue.cg.token(FARTCOIN, Class::Interactive).await.unwrap();
        let markets = venue.markets().await.unwrap();
        assert_eq!(markets[0].symbol, FARTCOIN);

        let pool = markets[0].pool.clone().unwrap();
        fake.reply(
            &format!("/onchain/networks/solana/pools/multi/{pool}"),
            [fixture("pools_multi")],
        );
        let venue = SpotVenue {
            tickers: TtlCache::new(TICKERS_TTL),
            ..venue
        };
        let tickers = venue.tickers().await.unwrap();
        assert_eq!(tickers.len(), 1);
        assert_eq!(tickers[0].market_id, format!("solana:{FARTCOIN}"));
        assert!(tickers[0].last > 0.0);
    }

    #[tokio::test]
    async fn rejects_orders_and_non_mint_symbols() {
        let venue = SpotVenue::new(cg("http://127.0.0.1:9"));
        let err = venue.candles("../key", "1m", 0, 60).await.unwrap_err();
        assert!(matches!(err, Error::Rejected { code, .. } if code == "bad_mint"));
        assert!(venue.book(FARTCOIN).await.is_err());
    }
}
