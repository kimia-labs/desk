//! CoinGecko: keyed REST client, pacing, pools/candles, the `solana` data venue, `/v1/cg` routes.

mod candles;
mod client;
#[allow(
    dead_code,
    reason = "raw upstream shapes; slices read the remaining fields"
)]
mod dto;
#[cfg(test)]
pub(crate) mod fake;
pub(crate) mod funding;
pub(crate) mod launches;
mod limit;
mod pools;
mod routes;
mod spot;
pub(crate) mod stream;
pub(crate) mod valid;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_model::{DerivTicker, Error, Market, Result, TokenOverview};
use serde::Serialize;
use serde_json::Value;

use crate::cache::{Old, TtlCache};
use crate::config::Config;
use client::CgClient;
use limit::Class;
pub use routes::{OLD_HEADER, router};
pub use spot::SpotVenue;

const TOKEN_TTL: Duration = Duration::from_secs(30);
const REPLY_TTL: Duration = Duration::from_secs(30);
const SWEEP_EVERY: Duration = Duration::from_secs(60);
const KEY_SYNC_EVERY: Duration = Duration::from_secs(600);
/// shortcut: opened tokens past this are served but not listed as markets; evict if it fills.
const MAX_OPENED: usize = 500;
/// Expired answers kept per cache for when the credits are out.
const KEEP_OLD: usize = 500;

pub struct CoinGecko {
    client: CgClient,
    tokens: TtlCache<String, TokenOverview>,
    /// Route replies by path and query; any JSON so one cache and one sweep serve every route.
    replies: TtlCache<String, Value>,
    /// Tokens opened since start: the `solana` venue's markets.
    opened: Mutex<HashMap<String, Market>>,
    /// `CG_FUNDING_EXCHANGES`.
    funding_exchanges: Vec<String>,
    deriv: TtlCache<(), Vec<DerivTicker>>,
    launch_scores: routes::launch::Scores,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CgHealth {
    /// "ok" | "auth_failed" | "exhausted".
    status: &'static str,
    spent_today: f64,
    budget_today: f64,
}

impl CoinGecko {
    /// `None` when `CG_API_KEY` is unset or unusable: every `/v1/cg` route answers `coingecko_off`.
    pub fn from_config(cfg: &Config) -> Option<Arc<Self>> {
        match CgClient::new(cfg.cg_api_key.as_ref()?, cfg) {
            Ok(client) => Some(Self::new(client, cfg.cg_funding_exchanges.clone())),
            Err(e) => {
                tracing::warn!(error = %e, "CoinGecko off");
                None
            }
        }
    }

    fn new(client: CgClient, funding_exchanges: Vec<String>) -> Arc<Self> {
        Arc::new(Self {
            client,
            tokens: TtlCache::new(TOKEN_TTL).keep_old(KEEP_OLD),
            replies: TtlCache::new(REPLY_TTL).keep_old(KEEP_OLD),
            opened: Mutex::default(),
            funding_exchanges,
            deriv: TtlCache::new(funding::TTL).keep_old(1),
            launch_scores: routes::launch::Scores::new(),
        })
    }

    /// Key sync and cache sweeps until the process ends.
    pub fn spawn_upkeep(self: &Arc<Self>) {
        let cg = self.clone();
        tokio::spawn(async move {
            let mut sweep = tokio::time::interval(SWEEP_EVERY);
            let mut sync = tokio::time::interval(KEY_SYNC_EVERY);
            loop {
                tokio::select! {
                    _ = sweep.tick() => {
                        cg.tokens.sweep();
                        cg.replies.sweep();
                        cg.launch_scores.sweep();
                    }
                    _ = sync.tick() => {
                        if let Err(e) = cg.client.sync_key().await {
                            tracing::warn!(error = %e, "CoinGecko /key sync failed");
                        }
                    }
                }
            }
        });
    }

    pub fn health(&self) -> CgHealth {
        let (status, spent_today, budget_today) = self.client.usage();
        CgHealth {
            status,
            spent_today,
            budget_today,
        }
    }

    /// A token's overview (2 credits: info + pools); opening one lists it as a `solana` market.
    pub async fn token(&self, mint: &str, class: Class) -> Result<TokenOverview> {
        Ok(self.token_or_old(mint, class).await?.0)
    }

    /// `token`, which may be an old one while the credits are out.
    pub async fn token_or_old(
        &self,
        mint: &str,
        class: Class,
    ) -> Result<(TokenOverview, Option<Old>)> {
        let (token, old) = self
            .tokens
            .get_or_old(mint.to_owned(), || async {
                let (info, pools) = tokio::try_join!(
                    pools::token_info(&self.client, mint, class),
                    pools::token_pools(&self.client, mint, class)
                )?;
                pools::overview(info, &pools).ok_or_else(|| Error::Rejected {
                    code: "not_found".into(),
                    message: "token has no priced pool".into(),
                })
            })
            .await?;
        let mut opened = self.opened.lock().unwrap();
        if opened.len() < MAX_OPENED || opened.contains_key(mint) {
            opened.insert(mint.to_owned(), token.market.clone());
        }
        Ok((token, old))
    }

    pub fn markets(&self) -> Vec<Market> {
        self.opened.lock().unwrap().values().cloned().collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn cg(base: &str) -> Arc<CoinGecko> {
        CoinGecko::new(client::tests::client(base, "test"), vec![])
    }
}
