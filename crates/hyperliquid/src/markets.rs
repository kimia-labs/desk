//! Every market Desk lists here: the venue's own perps, perps of builder-deployed exchanges
//! ("xyz:TSLA") and spot pairs ("@107"). The own perps are always read fresh; the rest is a
//! dozen heavier requests, so it is kept for a while.

use std::time::{Duration, Instant};

use desk_model::{Decimal, Error, Result};
use futures_util::future::join_all;
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::Hyperliquid;
use crate::order::reject;
use crate::parse::{self, MarketMeta};

const FRESH: Duration = Duration::from_secs(300);
/// Asset ids of the first builder exchange start here, each has room for this many markets.
const BUILDER_ASSETS: u64 = 100_000;
const BUILDER_STEP: u64 = 10_000;

/// A market with its live numbers.
pub(crate) type Listed = (MarketMeta, Value);

/// Listed markets by exchange name; `SPOT` for the pairs.
type ByDex = Vec<(String, Vec<Listed>)>;

/// Read answers with when they came.
#[derive(Default)]
pub(crate) struct Markets {
    own: RwLock<Option<(Vec<Listed>, Instant)>>,
    more: RwLock<Option<(ByDex, Instant)>>,
    dexs: RwLock<Option<(Vec<String>, Instant)>>,
}

const SPOT: &str = "spot";

fn is_fresh<T>(kept: &Option<(T, Instant)>) -> bool {
    kept.as_ref().is_some_and(|(_, at)| at.elapsed() < FRESH)
}

fn with_numbers(list: Vec<MarketMeta>, numbers: &mut Value) -> Vec<Listed> {
    let rows = list.into_iter().enumerate();
    rows.map(|(i, m)| (m, numbers[i].take())).collect()
}

impl Hyperliquid {
    /// Own perps right now, everything else at most `FRESH` old.
    pub(crate) async fn load(&self) -> Result<Vec<Listed>> {
        let mut v = self.info(json!({"type": "metaAndAssetCtxs"})).await?;
        let mut list = with_numbers(parse::metas(&v[0], 0)?, &mut v[1]);
        *self.markets.own.write().await = Some((list.clone(), Instant::now()));
        list.extend(self.more().await);
        Ok(list)
    }

    /// What a failed read leaves out stays as it was; it must not take the own perps down.
    async fn more(&self) -> Vec<Listed> {
        let mut kept = self.markets.more.write().await;
        if !is_fresh(&kept) {
            let old = kept.take().map(|(l, _)| l).unwrap_or_default();
            let dexs = self.dexs().await.unwrap_or_else(|e| {
                tracing::warn!(%e, "hyperliquid: builder exchanges not read");
                vec![]
            });
            let builders = (dexs.iter().enumerate())
                .filter(|(_, name)| !name.is_empty())
                .map(|(i, name)| async move { (name.clone(), self.builder(i, name).await) });
            let (mut all, spot) = tokio::join!(join_all(builders), self.spot());
            all.push((SPOT.to_owned(), spot));
            let mut complete = !dexs.is_empty();
            let mut list = vec![];
            for (name, read) in all {
                let read = read.unwrap_or_else(|e| {
                    tracing::warn!(%e, name, "hyperliquid: markets not read");
                    complete = false;
                    let old = old.iter().find(|(n, _)| *n == name);
                    old.map(|(_, l)| l.clone()).unwrap_or_default()
                });
                list.push((name, read));
            }
            // an incomplete list is asked for again next time
            let now = Instant::now();
            let at = if complete {
                Some(now)
            } else {
                now.checked_sub(FRESH)
            };
            *kept = Some((list, at.unwrap_or(now)));
        }
        let lists = kept.iter().flat_map(|(l, _)| l);
        lists.flat_map(|(_, l)| l.clone()).collect()
    }

    async fn builder(&self, index: usize, name: &str) -> Result<Vec<Listed>> {
        let mut v = self
            .info(json!({"type": "metaAndAssetCtxs", "dex": name}))
            .await?;
        let first = BUILDER_ASSETS + BUILDER_STEP * index as u64;
        Ok(with_numbers(parse::metas(&v[0], first)?, &mut v[1]))
    }

    async fn spot(&self) -> Result<Vec<Listed>> {
        parse::spot_pairs(&self.info(json!({"type": "spotMetaAndAssetCtxs"})).await?)
    }

    /// Exchange names in the venue's order, which asset ids are made from. The first is the
    /// venue's own: "".
    pub(crate) async fn dexs(&self) -> Result<Vec<String>> {
        let mut kept = self.markets.dexs.write().await;
        if !is_fresh(&kept) {
            let read = self.info(json!({"type": "perpDexs"})).await.and_then(|v| {
                let rows = v.as_array().filter(|r| !r.is_empty());
                let rows = rows.ok_or_else(|| Error::Decode("no exchange list".into()))?;
                let name = |r: &Value| r["name"].as_str().unwrap_or_default().to_owned();
                Ok(rows.iter().map(name).collect())
            });
            match (read, &*kept) {
                (Ok(names), _) => *kept = Some((names, Instant::now())),
                // names are only ever added
                (Err(e), Some(_)) => tracing::warn!(%e, "hyperliquid: exchange list not read"),
                (Err(e), None) => return Err(e),
            }
        }
        Ok(kept.as_ref().map(|(l, _)| l.clone()).unwrap_or_default())
    }

    /// Spot pairs with their price.
    pub(crate) async fn pairs(&self) -> Vec<(MarketMeta, f64)> {
        let all = self.more().await.into_iter();
        all.filter(|(m, _)| m.spot)
            .filter_map(|(m, v)| Some((m, parse::num(&v, "markPx")?)))
            .collect()
    }

    pub(crate) async fn metas(&self) -> Result<Vec<MarketMeta>> {
        if let Some((own, at)) = &*self.markets.own.read().await
            && at.elapsed() < FRESH
        {
            let mut list: Vec<_> = own.iter().map(|(m, _)| m.clone()).collect();
            list.extend(self.more().await.into_iter().map(|(m, _)| m));
            return Ok(list);
        }
        Ok(self.load().await?.into_iter().map(|(m, _)| m).collect())
    }

    pub(crate) async fn meta(&self, symbol: &str) -> Result<MarketMeta> {
        let is = |m: &MarketMeta| m.symbol == symbol && !m.delisted;
        // the common case needs nothing but the own perps
        if let Some((own, at)) = &*self.markets.own.read().await
            && at.elapsed() < FRESH
            && let Some((m, _)) = own.iter().find(|(m, _)| is(m))
        {
            return Ok(m.clone());
        }
        (self.metas().await?.into_iter().find(is)).ok_or_else(|| {
            let what = format!("Hyperliquid has no market {symbol}");
            reject("unknown_symbol", what)
        })
    }

    /// Asks only the list the market is on.
    pub(crate) async fn mark(&self, m: &MarketMeta) -> Result<Decimal> {
        let numbers = if m.spot {
            let row = self.spot().await?.into_iter();
            row.filter(|(x, _)| x.asset == m.asset)
                .map(|(_, v)| v)
                .next()
        } else {
            let dex = parse::dex_of(&m.symbol);
            let mut ask = json!({"type": "metaAndAssetCtxs"});
            if !dex.is_empty() {
                ask["dex"] = json!(dex);
            }
            let mut v = self.info(ask).await?;
            let names = v[0]["universe"].as_array().into_iter().flatten();
            let at = names.map(|r| &r["name"]).position(|n| *n == m.symbol);
            at.map(|i| v[1][i].take())
        };
        (numbers.and_then(|v| parse::dec(&v, "markPx")))
            .ok_or_else(|| Error::Decode(format!("no mark for {}", m.symbol)))
    }
}
