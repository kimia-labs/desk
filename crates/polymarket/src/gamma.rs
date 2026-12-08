//! Gamma: market metadata. Responses are CDN-cached ~300s: fine for ids, ticks and resolution,
//! never for live prices.

use desk_model::{Error, Result};
use serde::Deserialize;

use crate::http::{Http, num};

pub const GAMMA_URL: &str = "https://gamma-api.polymarket.com";

/// A binary market. Gamma `id` = Jupiter `POLY-<id>`.
#[derive(Debug, Clone, PartialEq)]
pub struct GammaMarket {
    pub id: String,
    pub condition_id: String,
    pub question: String,
    /// CLOB token ids `[yes, no]` (outcome order as listed by Gamma).
    pub tokens: [String; 2],
    /// Outcome prices `[yes, no]`, CDN-delayed.
    pub outcome_prices: [f64; 2],
    pub tick: f64,
    pub min_size: f64,
    pub closed: bool,
    /// Index into `tokens` of the winning outcome, once closed with a 1/0 price.
    pub resolved: Option<usize>,
    /// Taker fee rate `r` (fee = r·C·p·(1−p)); 0 when fees are off. Makers pay none.
    pub fee_rate: f64,
}

pub struct Gamma {
    http: Http,
}

impl Gamma {
    pub fn new(base_url: &str) -> Self {
        Self {
            http: Http::new(base_url),
        }
    }

    /// `GET /markets/{id}`. Unknown id: `Error::Rejected { code: "404" }`.
    pub async fn market(&self, id: &str) -> Result<GammaMarket> {
        self.http
            .get::<RawMarket>(&format!("/markets/{id}"), &[])
            .await?
            .parse()
    }

    /// `GET /markets?condition_ids=`: works for every market, including Jupiter team markets
    /// (`POLY-<n>-<idx>`) whose id Gamma doesn't know.
    pub async fn market_by_condition(&self, condition_id: &str) -> Result<GammaMarket> {
        self.http
            .get::<Vec<RawMarket>>("/markets", &[("condition_ids", condition_id.to_owned())])
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::Rejected {
                code: "404".into(),
                message: format!("no market for condition {condition_id}"),
            })?
            .parse()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMarket {
    id: String,
    condition_id: String,
    #[serde(default)]
    question: String,
    /// JSON-encoded string arrays.
    clob_token_ids: String,
    outcome_prices: String,
    order_price_min_tick_size: f64,
    order_min_size: f64,
    #[serde(default)]
    closed: bool,
    #[serde(default)]
    fees_enabled: bool,
    #[serde(default)]
    fee_schedule: Option<FeeSchedule>,
}

#[derive(Deserialize)]
struct FeeSchedule {
    rate: f64,
}

impl RawMarket {
    fn parse(self) -> Result<GammaMarket> {
        let pair = |what: &str, s: &str| -> Result<[String; 2]> {
            serde_json::from_str(s).map_err(|e| {
                Error::Decode(format!("gamma {what} {s:?}: {e} (not a binary market?)"))
            })
        };
        let tokens = pair("clobTokenIds", &self.clob_token_ids)?;
        let [yes, no] = pair("outcomePrices", &self.outcome_prices)?;
        let outcome_prices = [num(&yes)?, num(&no)?];
        let resolved = if self.closed {
            outcome_prices.iter().position(|&p| p == 1.0)
        } else {
            None
        };
        Ok(GammaMarket {
            id: self.id,
            condition_id: self.condition_id,
            question: self.question,
            tokens,
            outcome_prices,
            tick: self.order_price_min_tick_size,
            min_size: self.order_min_size,
            closed: self.closed,
            resolved,
            fee_rate: match (self.fees_enabled, self.fee_schedule) {
                (true, Some(f)) => f.rate,
                _ => 0.0,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> GammaMarket {
        serde_json::from_str::<RawMarket>(s)
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn open_market() {
        let m = parse(include_str!("../tests/fixtures/gamma_market.json"));
        assert_eq!(m.id, "3215008");
        assert!(m.condition_id.starts_with("0x8a4196"));
        assert!(m.tokens[0].starts_with("1116621296"));
        assert!(m.tokens[1].starts_with("9448396543"));
        assert_eq!(m.outcome_prices, [0.9775, 0.0225]);
        assert_eq!((m.tick, m.min_size), (0.001, 5.0));
        assert!(!m.closed);
        assert_eq!(m.resolved, None);
        assert_eq!(m.fee_rate, 0.01);
    }

    #[test]
    fn closed_market_resolved_to_no() {
        let m = parse(include_str!("../tests/fixtures/gamma_market_closed.json"));
        assert!(m.closed);
        assert_eq!(m.resolved, Some(1));
        assert_eq!(m.tick, 0.01);
        assert_eq!(m.fee_rate, 0.0, "no fee schedule = no venue fee");
    }

    #[tokio::test]
    async fn market_by_id_and_404() {
        let one = || -> serde_json::Value {
            serde_json::from_str(include_str!("../tests/fixtures/gamma_market.json")).unwrap()
        };
        let f = crate::fake::serve(move |_, path, _| match path {
            "/markets/3215008" => (200, one()),
            "/markets?condition_ids=0xabc" => (200, serde_json::json!([one()])),
            "/markets?condition_ids=0xnone" => (200, serde_json::json!([])),
            _ => (
                404,
                serde_json::json!({"type": "not found error", "error": "id not found"}),
            ),
        })
        .await;
        let g = Gamma::new(&f.url);
        assert_eq!(g.market("3215008").await.unwrap().id, "3215008");
        assert_eq!(g.market_by_condition("0xabc").await.unwrap().fee_rate, 0.01);
        assert!(matches!(
            g.market_by_condition("0xnone").await,
            Err(Error::Rejected { code, .. }) if code == "404"
        ));
        assert!(matches!(
            g.market("1").await,
            Err(Error::Rejected { code, .. }) if code == "404"
        ));
    }
}
