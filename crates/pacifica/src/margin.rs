//! Margin mode per market, and margin of isolated positions.

use desk_model::{Decimal, Error, MarginMode, Pubkey, Result, Side, SignPurpose, Signer};
use serde_json::{Map, Value, json};

use crate::Pacifica;
use crate::canonical::Built;
use crate::parse::{self, MarketMeta};
use crate::rest::Prio;

fn reject(code: &str, message: String) -> Error {
    Error::Rejected {
        code: code.into(),
        message,
    }
}

fn op(path: &'static str, op: &'static str, data: Value) -> Built {
    let data = match data {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    Built { path, op, data }
}

/// Markets left at cross are not in the list.
fn mode(settings: &Value, m: &MarketMeta) -> MarginMode {
    let rows = settings["margin_settings"].as_array().into_iter().flatten();
    let is_isolated = m.isolated_only
        || rows
            .filter(|r| r["symbol"] == m.symbol.as_str())
            .any(|r| r["isolated"] == true);
    match is_isolated {
        true => MarginMode::Isolated,
        false => MarginMode::Cross,
    }
}

impl Pacifica {
    pub(crate) async fn mode_of(&self, m: &MarketMeta, account: &Pubkey) -> Result<MarginMode> {
        let q = [("account", account.to_string())];
        Ok(mode(&self.rest.get("/account/settings", &q).await?, m))
    }

    pub(crate) async fn change_mode(
        &self,
        symbol: &str,
        want: MarginMode,
        signer: &dyn Signer,
    ) -> Result<()> {
        let (m, account) = (self.meta(symbol).await?, self.account_for(signer));
        if m.isolated_only && want == MarginMode::Cross {
            let what = format!("{symbol} is isolated-margin only");
            return Err(reject("isolated_only", what));
        }
        if self.mode_of(&m, &account).await? == want {
            return Ok(());
        }
        let data = json!({"symbol": m.symbol, "is_isolated": want == MarginMode::Isolated});
        let op = op("/account/margin", "update_margin_mode", data);
        self.signed_post(op, account, signer, SignPurpose::Trade, Prio::Write)
            .await
            .map(drop)
    }

    /// The venue only documents adding.
    pub(crate) async fn add_margin(
        &self,
        symbol: &str,
        side: Side,
        usd: Decimal,
        signer: &dyn Signer,
    ) -> Result<()> {
        if usd.is_sign_negative() {
            let what = "Pacifica gives margin back only when the position closes";
            return Err(reject("keeps_margin", what.into()));
        }
        let usd = usd.trunc_with_scale(6);
        if usd.is_zero() {
            return Err(reject("local_margin", "amount must be above 0".into()));
        }
        let account = self.account_for(signer);
        let q = [("account", account.to_string())];
        let open = parse::positions_rest(&self.rest.get("/positions", &q).await?)?;
        let is_it = |p: &&parse::Pos| {
            p.symbol == symbol && p.amount > 0.0 && p.long == (side == Side::Long)
        };
        let position = (open.iter().find(is_it))
            .ok_or_else(|| reject("no_position", format!("no open {symbol} position")))?;
        if !position.isolated {
            let what = "a cross position has no margin of its own";
            return Err(reject("cross", what.into()));
        }
        let data = json!({"symbol": symbol, "amount": format!("{usd:.6}")});
        let op = op(
            "/positions/add_isolated_margin",
            "add_isolated_margin",
            data,
        );
        self.signed_post(op, account, signer, SignPurpose::Trade, Prio::Critical)
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::message;

    /// The bytes the docs' Python makes: sorted keys, no spaces.
    #[test]
    fn margin_ops_sign_the_documented_message() {
        let d = json!({"symbol": "BTC", "is_isolated": false});
        let o = op("/account/margin", "update_margin_mode", d);
        assert_eq!(
            message(o.op, &o.data, 1716200000000, 30000).unwrap(),
            r#"{"data":{"is_isolated":false,"symbol":"BTC"},"expiry_window":30000,"timestamp":1716200000000,"type":"update_margin_mode"}"#
        );
    }

    #[test]
    fn a_market_not_listed_is_cross() {
        let row = json!({"symbol":"SOL","isolated":true,"leverage":5});
        let s = json!({"margin_settings": [row]});
        let m = |symbol: &str, isolated_only| MarketMeta {
            isolated_only,
            symbol: symbol.into(),
            ..crate::tests::sol_meta()
        };
        assert_eq!(mode(&s, &m("SOL", false)), MarginMode::Isolated);
        assert_eq!(mode(&s, &m("BTC", false)), MarginMode::Cross);
        assert_eq!(mode(&s, &m("GOLD", true)), MarginMode::Isolated);
    }

    #[tokio::test]
    async fn margin_goes_only_into_an_open_isolated_position() {
        use crate::canonical::tests::FakeSigner;
        use crate::tests::{fake, ok};
        let sol = json!({"symbol":"SOL","tick_size":"0.01","lot_size":"0.01","max_leverage":20});
        let row = |s: &str, isolated| {
            json!({"symbol":s,"side":"bid","amount":"1","entry_price":"100",
                   "margin":"10","isolated":isolated})
        };
        let (p, sent) = fake(&[
            ("/info", &[ok(json!([sol]))]),
            ("/account/settings", &[ok(json!({}))]),
            ("/account/margin", &[ok(json!({}))]),
            (
                "/positions",
                &[ok(json!([row("SOL", true), row("BTC", false)]))],
            ),
            ("/positions/add_isolated_margin", &[ok(json!({}))]),
        ])
        .await;
        let key = FakeSigner::main();
        let d = |s: &str| s.parse::<Decimal>().unwrap();
        for (symbol, side, usd, code) in [
            ("SOL", Side::Long, "-5", "keeps_margin"),
            ("SOL", Side::Long, "0", "local_margin"),
            ("SOL", Side::Short, "5", "no_position"),
            ("BTC", Side::Long, "5", "cross"),
        ] {
            let e = p.add_margin(symbol, side, d(usd), &key).await.unwrap_err();
            assert!(matches!(e, Error::Rejected { code: c, .. } if c == code));
        }
        assert!(sent.lock().unwrap().is_empty());
        p.add_margin("SOL", Side::Long, d("5.5"), &key)
            .await
            .unwrap();
        p.change_mode("SOL", MarginMode::Cross, &key).await.unwrap();
        p.change_mode("SOL", MarginMode::Isolated, &key)
            .await
            .unwrap();
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 2, "already cross: nothing to send");
        assert_eq!(sent[0].1["amount"], "5.500000");
        assert_eq!(sent[1].1["is_isolated"], true);
    }
}
