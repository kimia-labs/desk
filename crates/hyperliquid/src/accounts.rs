//! The account across the venue's own perps, builder-deployed exchanges (each with its own money
//! and positions) and spot.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use desk_model::{Decimal, Error, MarginMode, Result, Side, Signer, VenueAccount};
use futures_util::future::join_all;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};

use crate::Hyperliquid;
use crate::order::{self, reject};
use crate::parse::{self, MarketMeta};

/// How often exchanges without money are looked at, and the margin mode is asked for: the calls
/// saved pay for reading several exchanges.
const SLOW_EVERY: Duration = Duration::from_secs(60);
/// `Decimal` dollars to the venue's millionths.
const MICRO: i64 = 1_000_000;

#[derive(Default)]
pub(crate) struct AccountCache {
    user: String,
    /// Builder exchanges the account has money or positions on.
    used: BTreeSet<String>,
    looked: Option<Instant>,
    mode: Option<(String, Instant)>,
}

fn in_use(state: &Value) -> bool {
    let has_money = parse::num(&state["marginSummary"], "accountValue").is_some_and(|v| v != 0.0);
    has_money || (state["assetPositions"].as_array()).is_some_and(|p| !p.is_empty())
}

impl Hyperliquid {
    fn cache(&self, user: &str) -> std::sync::MutexGuard<'_, AccountCache> {
        let mut c = self.accounts.lock().unwrap_or_else(|e| e.into_inner());
        if c.user != user {
            *c = AccountCache {
                user: user.to_owned(),
                ..AccountCache::default()
            };
        }
        c
    }

    /// An order or fill on `coin`: its exchange is read from now on.
    pub(crate) fn note_coin(&self, user: &str, coin: &str) {
        let dex = parse::dex_of(coin);
        if !dex.is_empty() {
            self.cache(user).used.insert(dex.to_owned());
        }
    }

    pub(crate) async fn perp_state(&self, user: &str, dex: &str) -> Result<Value> {
        let mut ask = json!({"type": "clearinghouseState", "user": user});
        if !dex.is_empty() {
            ask["dex"] = json!(dex);
        }
        self.info(ask).await
    }

    /// The own perp account first, then the builder exchanges in use.
    async fn perp_states(&self, user: &str) -> Result<Vec<(String, Value)>> {
        let (used, look) = {
            let c = self.cache(user);
            let old = c.looked.is_none_or(|t| t.elapsed() >= SLOW_EVERY);
            (c.used.clone(), old)
        };
        let names: Vec<String> = if look {
            // without the names positions could be missed
            self.dexs().await?.into_iter().skip(1).collect()
        } else {
            used.iter().cloned().collect()
        };
        let builders = (names.iter()).map(|dex| async move { self.perp_state(user, dex).await });
        let (own, read) = tokio::join!(self.perp_state(user, ""), join_all(builders));
        let mut out = vec![(String::new(), own?)];
        for (name, state) in names.into_iter().zip(read) {
            match state {
                Ok(v) if in_use(&v) || used.contains(&name) => out.push((name, v)),
                Ok(_) => {}
                Err(e) if used.contains(&name) => return Err(e),
                Err(e) => tracing::warn!(%e, name, "hyperliquid: exchange account not read"),
            }
        }
        let mut c = self.cache(user);
        c.used
            .extend(out.iter().skip(1).map(|(name, _)| name.clone()));
        if look {
            c.looked = Some(Instant::now());
        }
        Ok(out)
    }

    async fn mode(&self, user: &str) -> Result<String> {
        if let Some((mode, at)) = &self.cache(user).mode
            && at.elapsed() < SLOW_EVERY
        {
            return Ok(mode.clone());
        }
        let v = self
            .info(json!({"type": "userAbstraction", "user": user}))
            .await?;
        let mode = v.as_str().unwrap_or_default().to_owned();
        self.cache(user).mode = Some((mode.clone(), Instant::now()));
        Ok(mode)
    }

    /// Open orders everywhere. The all-in-one read isn't in the venue's docs, so each exchange is
    /// asked when it is refused.
    pub(crate) async fn orders(&self, user: &str) -> Result<Value> {
        let ask = |dex: String| {
            self.info(json!({"type": "frontendOpenOrders", "user": user, "dex": dex}))
        };
        match ask("ALL_DEXS".into()).await {
            Err(Error::Http { .. }) => {}
            r => return r,
        }
        let mut all = vec![];
        for r in join_all(self.dexs().await?.into_iter().map(ask)).await {
            all.extend(r?.as_array().cloned().unwrap_or_default());
        }
        Ok(Value::Array(all))
    }

    /// Prices for the coins held. A unified account's equity counts them, so without prices it
    /// would look like a loss.
    async fn pairs_for(&self, spot: &Value, unified: bool) -> Result<Vec<(MarketMeta, f64)>> {
        if !parse::holds_coins(spot) {
            return Ok(vec![]);
        }
        let pairs = self.pairs().await;
        match unified && pairs.is_empty() {
            true => Err(Error::Decode("no spot prices for the coins held".into())),
            false => Ok(pairs),
        }
    }

    pub(crate) async fn account_for(&self, user: &str) -> Result<VenueAccount> {
        let (perps, spot, mode, orders, twaps) = tokio::try_join!(
            self.perp_states(user),
            self.info(json!({"type": "spotClearinghouseState", "user": user})),
            self.mode(user),
            self.orders(user),
            self.running_twaps(user),
        )?;
        self.guards()
            .plan(&parse::merged_positions(&perps), &orders);
        let pairs = self.pairs_for(&spot, parse::is_unified(&mode)).await?;
        parse::account(parse::Read {
            perps: &perps,
            spot: &spot,
            mode: &mode,
            orders: &orders,
            pairs: &pairs,
            twaps,
        })
    }

    /// `(leverage, is it isolated)` the account has on a perp.
    pub(crate) async fn leverage_now(&self, user: &str, symbol: &str) -> Result<(u32, bool)> {
        let v = self
            .info(json!({"type": "activeAssetData", "user": user, "coin": symbol}))
            .await?;
        let now = &v["leverage"];
        let value = now["value"].as_u64().and_then(|n| u32::try_from(n).ok());
        let value = value.ok_or_else(|| Error::Decode(format!("no leverage for {symbol}")))?;
        Ok((value, now["type"] == "isolated"))
    }

    pub(crate) async fn change_mode(
        &self,
        m: &MarketMeta,
        mode: MarginMode,
        user: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        if m.spot {
            return Err(reject("spot", "spot markets have no margin"));
        }
        let isolated = mode == MarginMode::Isolated;
        if m.isolated_only && !isolated {
            let what = format!("{} is isolated-margin only", m.symbol);
            return Err(reject("isolated_only", what));
        }
        let (leverage, now) = self.leverage_now(user, &m.symbol).await?;
        if now == isolated {
            return Ok(());
        }
        let action = order::leverage_action(m.asset, leverage, !isolated);
        self.send(&action, &[], signer).await.map(drop)
    }

    /// The position is read first: the venue's action names no side and no mode.
    pub(crate) async fn change_margin(
        &self,
        m: &MarketMeta,
        side: Side,
        usd: Decimal,
        user: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        let units = (usd * Decimal::from(MICRO)).trunc().to_i64();
        let units = units
            .filter(|n| *n != 0)
            .ok_or_else(|| reject("local_margin", "amount must be at least 0.000001"))?;
        if units < 0 && m.keeps_margin {
            let what = "this market only gives margin back when the position closes";
            return Err(reject("keeps_margin", what));
        }
        let state = self.perp_state(user, parse::dex_of(&m.symbol)).await?;
        let rows = state["assetPositions"].as_array().into_iter().flatten();
        let position = rows
            .map(|r| &r["position"])
            .find(|p| p["coin"] == m.symbol)
            .filter(|p| {
                parse::num(p, "szi").is_some_and(|s| s != 0.0 && (s > 0.0) == (side == Side::Long))
            })
            .ok_or_else(|| reject("no_position", format!("no open {} position", m.symbol)))?;
        if position["leverage"]["type"] != "isolated" {
            return Err(reject("cross", "a cross position has no margin of its own"));
        }
        let action = order::margin_action(m.asset, units);
        self.send(&action, &[], signer).await.map(drop)
    }
}
