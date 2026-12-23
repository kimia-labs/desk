//! Where followed wallets' trades come from, and the real `CopyWorld`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use async_trait::async_trait;
use desk_jup_predict::USDC_MINT;
use desk_model::{Decimal, Error, OrderRequest, OrderResult, Result, Side, TpSl, VenueId};
use desk_phoenix::tx::Rpc;
use serde_json::{Value, json};

use super::{CopySource, CopyWorld, Did, PerpNow, Seen, is_final, signed};
use crate::app::App;
use crate::spot::{self, WSOL};

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);
const USDT_MINT: &str = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB";
/// Transactions read per look; a busier wallet is caught up on in the next ones.
const MAX_READS: usize = 20;
/// SOL that moves without a trade: fees, tips.
const DUST_SOL: f64 = 0.001;
const STATUS_CHECKS: u32 = 6;

/// What a confirmed transaction (`getTransaction` json) traded for `owner`. None: no trade, or
/// not signed by them, so nobody can feed Desk a trade by sending the wallet something.
pub(crate) fn swap_of(tx: &Value, owner: &str) -> Option<Did> {
    let meta = &tx["meta"];
    let message = &tx["transaction"]["message"];
    if !meta["err"].is_null() {
        return None;
    }
    let me = (message["accountKeys"].as_array()?.iter()).position(|k| k == owner)?;
    if me as u64 >= message["header"]["numRequiredSignatures"].as_u64()? {
        return None;
    }
    let (mut before, mut after) = (HashMap::new(), HashMap::new());
    // the owner's and those of its token accounts: opening or closing one moves rent between them
    let mut accounts = BTreeSet::from([me as u64]);
    for (k, sums) in [
        ("preTokenBalances", &mut before),
        ("postTokenBalances", &mut after),
    ] {
        for b in meta[k].as_array()?.iter().filter(|b| b["owner"] == owner) {
            let amount: f64 = (b["uiTokenAmount"]["uiAmountString"].as_str()?)
                .parse()
                .ok()?;
            *sums.entry(b["mint"].as_str()?.to_owned()).or_insert(0.0) += amount;
            accounts.insert(b["accountIndex"].as_u64()?);
        }
    }
    let mut lamports = if me == 0 { meta["fee"].as_i64()? } else { 0 };
    for i in accounts {
        let of = |k: &str| meta[k][i as usize].as_i64();
        lamports += of("postBalances")? - of("preBalances")?;
    }
    let sol = lamports as f64 / 1e9;
    let had = |m: &str| before.get(m).copied().unwrap_or(0.0);
    let gained = |m: &str| after.get(m).copied().unwrap_or(0.0) - had(m);
    let stable = gained(USDC_MINT) + gained(USDT_MINT);
    let mints: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let moved: Vec<&String> = (mints.into_iter())
        .filter(|m| ![USDC_MINT, USDT_MINT, WSOL].contains(&m.as_str()) && gained(m) != 0.0)
        .collect();
    let paid = |sign: f64| stable * sign > 0.0 || sol * sign > DUST_SOL;
    match moved[..] {
        [] if stable * sol < 0.0 && sol.abs() > DUST_SOL => {
            Some(Did::Other("a swap between SOL and dollars".into()))
        }
        [mint] => {
            let amount = gained(mint);
            // got a token and paid, or gave one and was paid; anything else is a transfer
            if !paid(-amount.signum()) || paid(amount.signum()) {
                return None;
            }
            Some(Did::Swap {
                mint: mint.clone(),
                is_buy: amount > 0.0,
                amount: amount.abs(),
                stable: stable.abs(),
                sol: if sol.abs() > DUST_SOL { sol.abs() } else { 0.0 },
                share: (-amount / had(mint)).clamp(0.0, 1.0),
            })
        }
        [a, b] if gained(a) * gained(b) < 0.0 => {
            Some(Did::Other("a swap of one token for another".into()))
        }
        _ => None,
    }
}

async fn solana(address: &str, since_ms: i64, known: &HashSet<String>) -> Result<Vec<Seen>> {
    let rpc = Rpc::new(&crate::rpc_url());
    // shortcut: 100 signatures per look; a wallet with more in 5 seconds is a bot nobody can
    // follow by hand either
    let params = json!([address, {"limit": 100, "commitment": "confirmed"}]);
    let list = rpc.call("getSignaturesForAddress", params).await?;
    let list = (list.as_array()).ok_or_else(|| Error::Decode("signatures".into()))?;
    let mut out = vec![];
    let mut reads = 0;
    // oldest first
    for s in list.iter().rev() {
        let (Some(key), Some(at)) = (s["signature"].as_str(), s["blockTime"].as_i64()) else {
            continue;
        };
        let at_ms = at * 1_000;
        if at_ms < since_ms || known.contains(key) {
            continue;
        }
        let mut did = None;
        if s["err"].is_null() {
            if reads == MAX_READS {
                break;
            }
            reads += 1;
            // not served yet, or a refusal: next time
            let Ok(tx) = rpc.transaction(key).await else {
                continue;
            };
            if tx.is_null() {
                continue;
            }
            did = swap_of(&tx, address);
        }
        out.push(Seen {
            key: key.into(),
            at_ms,
            did,
        });
    }
    Ok(out)
}

/// `userFillsByTime`: the part fills of one order at one moment are one trade.
pub(crate) fn perp_trades(fills: &Value) -> Result<Vec<Seen>> {
    let bad = || Error::Decode("hyperliquid fills".into());
    let mut groups: BTreeMap<(i64, u64), Vec<&Value>> = BTreeMap::new();
    for f in fills.as_array().ok_or_else(bad)? {
        let key = (f["time"].as_i64(), f["oid"].as_u64());
        let (Some(at), Some(oid)) = key else {
            return Err(bad());
        };
        groups.entry((at, oid)).or_default().push(f);
    }
    let num = |f: &Value, k: &str| -> Result<f64> {
        f[k].as_str().and_then(|s| s.parse().ok()).ok_or_else(bad)
    };
    (groups.into_iter())
        .map(|((at_ms, oid), fills)| {
            let coin = fills[0]["coin"].as_str().ok_or_else(bad)?;
            let is_buy = fills[0]["side"] == "B";
            let (mut size, mut usd, mut start) = (0.0, 0.0, 0.0_f64);
            for f in &fills {
                let (sz, px, before) = (num(f, "sz")?, num(f, "px")?, num(f, "startPosition")?);
                size += sz;
                usd += sz * px;
                // of a close: the position before its first part
                if before.abs() > start.abs() {
                    start = before;
                }
            }
            let opens = fills[0]["dir"].as_str().unwrap_or("").starts_with("Open");
            let did = if coin.contains(['@', '/']) {
                Did::Other("a Hyperliquid spot trade".into())
            } else if coin.contains(':') {
                Did::Other(format!("{coin} is not on Hyperliquid's own market list"))
            } else {
                Did::Perp {
                    coin: coin.into(),
                    long: if opens { is_buy } else { !is_buy },
                    opens,
                    size,
                    px: usd / size,
                    share: match start == 0.0 {
                        true => 1.0,
                        false => (size / start.abs()).min(1.0),
                    },
                    flips: !opens && size > start.abs() * 1.000_001,
                }
            };
            Ok(Seen {
                key: format!("{oid}:{at_ms}"),
                at_ms,
                did: Some(did),
            })
        })
        .collect()
}

async fn hyperliquid(address: &str, since_ms: i64) -> Result<Vec<Seen>> {
    let net = |e: reqwest::Error| Error::Network(e.without_url().to_string());
    let body = json!({"type": "userFillsByTime", "user": address, "startTime": since_ms});
    let r = (HTTP.post(format!("{}/info", desk_hyperliquid::MAINNET)))
        .json(&body)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(net)?;
    match r.status().as_u16() {
        200 => perp_trades(&r.json().await.map_err(net)?),
        429 => Err(Error::RateLimited {
            retry_after_ms: 5_000,
        }),
        status => Err(Error::Http {
            status,
            body: String::new(),
        }),
    }
}

const HL: VenueId = VenueId::Hyperliquid;

#[async_trait]
impl CopyWorld for Arc<App> {
    async fn recent(
        &self,
        source: CopySource,
        address: &str,
        since_ms: i64,
        known: &HashSet<String>,
    ) -> Result<Vec<Seen>> {
        match source {
            CopySource::Solana => solana(address, since_ms, known).await,
            CopySource::Hyperliquid => hyperliquid(address, since_ms).await,
        }
    }
    async fn token(&self, mint: &str) -> Result<(String, bool)> {
        spot::token_info(mint).await
    }
    async fn perp(&self, coin: &str) -> Result<PerpNow> {
        let (markets, book, account) =
            tokio::try_join!(self.markets(HL), self.book(HL, coin), async {
                // the reason a trade can't be copied, in place of "not onboarded"
                self.account(HL).await.map_err(|e| match e {
                    Error::NotOnboarded => Error::Other("Hyperliquid is not linked in Desk".into()),
                    e => e,
                })
            })?;
        let m = (markets.iter().find(|m| m.symbol == coin))
            .ok_or_else(|| Error::Other(format!("Desk has no {coin} market on Hyperliquid")))?;
        let (Some(bid), Some(ask)) = (book.bids.first(), book.asks.first()) else {
            return Err(Error::Other("its order book is empty".into()));
        };
        let held = account.positions.iter().find(|p| p.symbol == coin);
        Ok(PerpNow {
            bid: bid.price,
            ask: ask.price,
            lot: m
                .lot
                .ok_or_else(|| Error::Decode("market without a lot".into()))?,
            min_size: m.min_size.unwrap_or(0.0),
            min_usd: m.min_notional_usd.unwrap_or(0.0),
            held: held.map_or(0.0, |p| signed(p.side, p.size)),
        })
    }
    async fn perp_order(&self, req: &OrderRequest) -> Result<OrderResult> {
        // Desk may have locked since the plan
        if let Some(why) = crate::auto::blocked(self, !req.reduce_only) {
            return Err(Error::Other(why));
        }
        let mut result = self.place_order(HL, req).await?.result;
        for _ in 0..STATUS_CHECKS {
            if is_final(&result) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            match self.order_status(HL, &req.client_id).await? {
                Some(r) => result = r,
                None => return Err(Error::Other("the order expired unfilled".into())),
            }
        }
        Ok(result)
    }
    async fn perp_stop(&self, coin: &str, long: bool, at: Decimal) -> Result<()> {
        if let Some(why) = crate::auto::blocked(self, false) {
            return Err(Error::Other(why));
        }
        let side = if long { Side::Long } else { Side::Short };
        let stop = TpSl {
            trigger_price: at,
            limit_price: None,
        };
        self.set_position_tpsl(HL, coin, side, None, Some(&stop))
            .await
    }
    async fn perp_status(&self, client_id: &str) -> Result<Option<OrderResult>> {
        self.order_status(HL, client_id).await
    }
    fn stay(&self, dir: &Path) -> Option<Box<dyn Send>> {
        let held = self.hold().ok()?;
        (self.wallet_dir() == dir).then(|| Box::new(held) as Box<dyn Send>)
    }
}
