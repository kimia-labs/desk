//! TWAPs the venue works itself, and its scheduled cancel. Both go on without Desk.

use std::collections::HashSet;
use std::time::Duration;

use desk_model::{Decimal, Error, OrderSide, Result, Signer, TwapRequest, VenueTwap};
use serde_json::{Value, json};

use crate::action::Val;
use crate::order::reject;
use crate::parse::{self, MarketMeta};
use crate::{Hyperliquid, now_ms};

/// How long after a lost answer the venue is asked whether the TWAP started.
const LOOK_AFTER: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 2_000 });
/// Clocks differ a little.
const CLOCK_SLACK_MS: i64 = 5_000;

fn start_action(m: &MarketMeta, req: &TwapRequest, size: Decimal) -> Val {
    let twap = vec![
        ("a", m.asset.into()),
        ("b", (req.side == OrderSide::Buy).into()),
        ("s", size.normalize().to_string().into()),
        ("r", req.reduce_only.into()),
        ("m", u64::from(req.minutes).into()),
        ("t", req.randomize.into()),
    ];
    Val::Map(vec![("type", "twapOrder".into()), ("twap", Val::Map(twap))])
}

fn stop_action(asset: u64, id: u64) -> Val {
    Val::Map(vec![
        ("type", "twapCancel".into()),
        ("a", asset.into()),
        ("t", id.into()),
    ])
}

fn schedule_action(at: Option<u64>) -> Val {
    let mut m = vec![("type", "scheduleCancel".into())];
    m.extend(at.map(|t| ("time", t.into())));
    Val::Map(m)
}

/// `twapStates` rows: `[id, state]`.
pub(crate) fn states(v: &Value) -> Vec<VenueTwap> {
    let rows = v.as_array().into_iter().flatten();
    rows.filter_map(|r| parse::twap(r[0].as_u64()?, &r[1]))
        .collect()
}

/// Started and not ended, from `twapHistory`.
fn still_running(history: &Value) -> Vec<VenueTwap> {
    let rows = || history.as_array().into_iter().flatten();
    let is_start = |r: &&Value| r["status"]["status"] == "activated";
    let ended: HashSet<u64> = (rows().filter(|r| !is_start(r)))
        .filter_map(|r| r["twapId"].as_u64())
        .collect();
    rows()
        .filter(is_start)
        .filter_map(|r| Some((r["twapId"].as_u64()?, r)))
        .filter(|(id, _)| !ended.contains(id))
        .filter_map(|(id, r)| parse::twap(id, &r["state"]))
        .collect()
}

/// `data.status` of an answer: "success", `{running}` or `{error}`.
fn status(mut answer: Value) -> Result<Value> {
    let v = answer["data"]["status"].take();
    match v["error"].as_str() {
        Some(e) => Err(reject("venue", e)),
        None => Ok(v),
    }
}

impl Hyperliquid {
    /// Pushed by the stream while it is up, asked for otherwise.
    pub(crate) async fn running_twaps(&self, user: &str) -> Result<Vec<VenueTwap>> {
        let pushed = self.twaps.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match pushed {
            Some(list) => Ok(list),
            None => self.read_twaps(user).await,
        }
    }

    /// shortcut: `twapHistory` answers but isn't in the docs; use their stream alone should it go.
    async fn read_twaps(&self, user: &str) -> Result<Vec<VenueTwap>> {
        let v = self
            .info(json!({"type": "twapHistory", "user": user}))
            .await?;
        Ok(still_running(&v))
    }

    pub(crate) fn set_twaps(&self, list: Option<Vec<VenueTwap>>) {
        *self.twaps.lock().unwrap_or_else(|e| e.into_inner()) = list;
    }

    pub(crate) async fn begin_twap(
        &self,
        req: &TwapRequest,
        user: &str,
        signer: &dyn Signer,
    ) -> Result<String> {
        let m = self.meta(&req.symbol).await?;
        if m.spot && (req.reduce_only || req.leverage.is_some()) {
            let what = "spot markets have no leverage or reduce-only orders";
            return Err(reject("spot", what));
        }
        let size = req.size.trunc_with_scale(m.size_decimals);
        if size <= Decimal::ZERO {
            return Err(reject("local_size", "size is below one lot"));
        }
        if let Some(want) = req.leverage.filter(|_| !req.reduce_only) {
            self.set_leverage(&m, want, user, signer).await?;
        }
        self.note_coin(user, &m.symbol);
        let sent_at = now_ms();
        let lost = match self.send(&start_action(&m, req, size), &[], signer).await {
            Ok(answer) => {
                let id = status(answer)?["running"]["twapId"].as_u64();
                match id {
                    Some(id) => return Ok(id.to_string()),
                    None => Error::Unknown("no TWAP id in the answer".into()),
                }
            }
            Err(e @ Error::Unknown(_)) => e,
            Err(e) => return Err(e),
        };
        // it has no client id: look for one that is just like it, and never send again
        tokio::time::sleep(LOOK_AFTER).await;
        let is_it = |t: &VenueTwap| {
            t.symbol == m.symbol
                && t.side == req.side
                && t.minutes == req.minutes
                && Decimal::try_from(t.size).ok().map(|s| s.normalize()) == Some(size.normalize())
                && t.started_at >= sent_at - CLOCK_SLACK_MS
        };
        let found = self.read_twaps(user).await.unwrap_or_default();
        match found.into_iter().find(is_it) {
            Some(t) => Ok(t.id),
            None => Err(lost),
        }
    }

    pub(crate) async fn end_twap(&self, symbol: &str, id: &str, signer: &dyn Signer) -> Result<()> {
        let number = id
            .parse()
            .map_err(|_| reject("local_order_id", "bad TWAP id"))?;
        let m = self.meta(symbol).await?;
        let done = status(
            self.send(&stop_action(m.asset, number), &[], signer)
                .await?,
        )?;
        if done != "success" {
            return Err(Error::Unknown(format!("unexpected answer {done}")));
        }
        if let Some(list) = &mut *self.twaps.lock().unwrap_or_else(|e| e.into_inner()) {
            list.retain(|t| t.id != id);
        }
        Ok(())
    }

    /// Every TWAP on `symbol` or everywhere; tries all of them.
    pub(crate) async fn end_twaps(
        &self,
        user: &str,
        symbol: Option<&str>,
        signer: &dyn Signer,
    ) -> Result<u32> {
        let mut list = self.running_twaps(user).await?;
        list.retain(|t| symbol.is_none_or(|s| s == t.symbol));
        let (mut done, mut failed) = (0, None);
        for t in &list {
            match self.end_twap(&t.symbol, &t.id, signer).await {
                Ok(()) => done += 1,
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        match failed {
            Some(e) => Err(Error::Other(format!(
                "stopped {done} of {} venue TWAPs: {e}",
                list.len()
            ))),
            None => Ok(done),
        }
    }

    pub(crate) async fn schedule(&self, at: Option<i64>, signer: &dyn Signer) -> Result<()> {
        let at = at.map(|t| t.max(0) as u64);
        self.send(&schedule_action(at), &[], signer).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{signed, tests::TestKey};

    /// From the official Python SDK's tests/signing_test.py.
    #[tokio::test]
    async fn scheduled_cancels_sign_like_the_sdk() {
        let key = TestKey::new();
        for (at, mainnet, r, s, v) in [
            (
                None,
                true,
                "0x6cdfb286702f5917e76cd9b3b8bf678fcc49aec194c02a73e6d4f16891195df9",
                "0x6557ac307fa05d25b8d61f21fb8a938e703b3d9bf575f6717ba21ec61261b2a0",
                27,
            ),
            (
                None,
                false,
                "0xc75bb195c3f6a4e06b7d395acc20bbb224f6d23ccff7c6a26d327304e6efaeed",
                "0x342f8ede109a29f2c0723bd5efb9e9100e3bbb493f8fb5164ee3d385908233df",
                28,
            ),
            (
                Some(123_456_789),
                true,
                "0x609cb20c737945d070716dcc696ba030e9976fcf5edad87afa7d877493109d55",
                "0x16c685d63b5c7a04512d73f183b3d7a00da5406ff1f8aad33f8ae2163bab758b",
                28,
            ),
            (
                Some(123_456_789),
                false,
                "0x4e4f2dbd4107c69783e251b7e1057d9f2b9d11cee213441ccfa2be63516dc5bc",
                "0x706c656b23428c8ba356d68db207e11139ede1670481a9e01ae2dfcdb0e1a678",
                27,
            ),
        ] {
            let body = signed(&schedule_action(at), 0, None, mainnet, &key).await;
            assert_eq!(body.unwrap()["signature"], json!({"r": r, "s": s, "v": v}));
        }
    }

    #[test]
    fn history_tells_what_still_runs() {
        let row = |id: u64, status: &str| {
            json!({"time":1,"twapId":id,"status":{"status":status},"state":{"coin":"BTC","side":"A",
                   "sz":"5.0","executedSz":"2.0","executedNtl":"90000","minutes":60,
                   "reduceOnly":true,"randomize":true,"timestamp":7}})
        };
        let v = json!([
            row(3, "activated"),
            row(2, "finished"),
            row(2, "activated"),
            row(1, "terminated"),
            row(1, "activated")
        ]);
        let [t] = &still_running(&v)[..] else {
            panic!()
        };
        assert_eq!((t.id.as_str(), t.size, t.filled), ("3", 5.0, 2.0));
        assert_eq!((t.avg_price, t.reduce_only), (Some(45_000.0), true));
    }
}
