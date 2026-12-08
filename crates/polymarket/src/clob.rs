//! CLOB REST reads: books, midpoints, best bid/ask, midpoint history. Unauthenticated.

use std::collections::HashMap;

use desk_model::Result;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::book::{Book, RawBook};
use crate::http::{Http, num};

pub const CLOB_URL: &str = "https://clob.polymarket.com";

/// Max items per batch POST body.
const BATCH: usize = 500;
/// `/prices-history` rejects wider `startTs..endTs` windows ("interval is too long").
const HISTORY_WINDOW_SECS: i64 = 15 * 86_400;

pub struct Clob {
    http: Http,
}

impl Clob {
    pub fn new(base_url: &str) -> Self {
        Self {
            http: Http::new(base_url),
        }
    }

    /// `GET /book`. No book for the token: `Error::Rejected { code: "404" }`.
    pub async fn book(&self, token: &str) -> Result<Book> {
        self.http
            .get::<RawBook>("/book", &[("token_id", token.to_string())])
            .await?
            .parse()
    }

    /// `POST /books`, chunked. Tokens without a book are left out.
    pub async fn books(&self, tokens: &[String]) -> Result<Vec<Book>> {
        let mut out = Vec::with_capacity(tokens.len());
        for chunk in tokens.chunks(BATCH) {
            let raw: Vec<RawBook> = self.http.post("/books", &ids(chunk)).await?;
            for b in raw {
                out.push(b.parse()?);
            }
        }
        Ok(out)
    }

    /// `POST /midpoints`, chunked. Token -> midpoint; tokens without a book are left out.
    pub async fn midpoints(&self, tokens: &[String]) -> Result<HashMap<String, f64>> {
        let mut out = HashMap::with_capacity(tokens.len());
        for chunk in tokens.chunks(BATCH) {
            let raw: HashMap<String, String> = self.http.post("/midpoints", &ids(chunk)).await?;
            for (t, p) in raw {
                out.insert(t, num(&p)?);
            }
        }
        Ok(out)
    }

    /// `POST /prices` with both sides per token. Token -> (best bid, best ask).
    pub async fn best_prices(
        &self,
        tokens: &[String],
    ) -> Result<HashMap<String, (Option<f64>, Option<f64>)>> {
        let mut out = HashMap::with_capacity(tokens.len());
        // Two body items per token.
        for chunk in tokens.chunks(BATCH / 2) {
            let body: Vec<Value> = chunk
                .iter()
                .flat_map(|t| {
                    [
                        json!({"token_id": t, "side": "BUY"}),
                        json!({"token_id": t, "side": "SELL"}),
                    ]
                })
                .collect();
            let raw: HashMap<String, HashMap<String, String>> =
                self.http.post("/prices", &body).await?;
            for (t, sides) in raw {
                // BUY = best bid, SELL = best ask.
                let side = |s: &str| sides.get(s).map(|p| num(p)).transpose();
                out.insert(t, (side("BUY")?, side("SELL")?));
            }
        }
        Ok(out)
    }

    /// `GET /prices-history`: midpoints `(unix secs, price)` in `[from, to]`, sorted, one per
    /// timestamp. Always one request: `startTs`+`endTs` is capped at 15 days, so longer
    /// ranges send `startTs` alone (no cap, verified 2026-12-08: runs to now) and trim here.
    pub async fn price_history(
        &self,
        token: &str,
        from_secs: i64,
        to_secs: i64,
        fidelity_min: u32,
    ) -> Result<Vec<(i64, f64)>> {
        #[derive(Deserialize)]
        struct Point {
            t: i64,
            p: f64,
        }
        #[derive(Deserialize)]
        struct Resp {
            history: Vec<Point>,
        }
        if to_secs <= from_secs {
            return Ok(vec![]);
        }
        let mut q = vec![
            ("market", token.to_string()),
            ("startTs", from_secs.max(0).to_string()),
            ("fidelity", fidelity_min.to_string()),
        ];
        if to_secs - from_secs <= HISTORY_WINDOW_SECS {
            q.push(("endTs", to_secs.to_string()));
        }
        let r: Resp = self.http.get("/prices-history", &q).await?;
        let mut out: Vec<(i64, f64)> = r
            .history
            .into_iter()
            .map(|p| (p.t, p.p))
            .filter(|(t, _)| (from_secs..=to_secs).contains(t))
            .collect();
        out.sort_by_key(|p| p.0);
        out.dedup_by_key(|p| p.0);
        Ok(out)
    }
}

fn ids(tokens: &[String]) -> Vec<Value> {
    tokens.iter().map(|t| json!({ "token_id": t })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;

    fn fixture(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    fn query(path: &str, k: &str) -> i64 {
        path.split(['?', '&'])
            .find_map(|kv| kv.strip_prefix(&format!("{k}=")))
            .unwrap()
            .parse()
            .unwrap()
    }

    #[tokio::test]
    async fn parses_batch_reads() {
        let f = fake::serve(|_, path, _| match path {
            "/midpoints" => (
                200,
                fixture(include_str!("../tests/fixtures/midpoints.json")),
            ),
            "/prices" => (200, fixture(include_str!("../tests/fixtures/prices.json"))),
            "/books" => (
                200,
                json!([fixture(include_str!("../tests/fixtures/book.json"))]),
            ),
            p if p.starts_with("/prices-history") => (
                200,
                fixture(include_str!("../tests/fixtures/prices_history.json")),
            ),
            _ => (404, json!({"error": "not found"})),
        })
        .await;
        let c = Clob::new(&f.url);
        let yes = "111662129652828266889360374468657435151479595863413519836161861837506140152890";
        let no = "94483965432909797688470702512207472940215538148754820061518518664128018848687";
        let toks = vec![yes.to_string(), no.to_string()];

        let mids = c.midpoints(&toks).await.unwrap();
        assert_eq!(mids[yes], 0.9775);
        assert_eq!(mids[no], 0.0225);

        let px = c.best_prices(&toks).await.unwrap();
        assert_eq!(px[yes], (Some(0.977), Some(0.978)));
        assert_eq!(px[no], (Some(0.022), Some(0.023)));
        let body = f.log.lock().unwrap()[1].2.clone();
        assert_eq!(body[0], json!({"token_id": yes, "side": "BUY"}));
        assert_eq!(body[1], json!({"token_id": yes, "side": "SELL"}));

        let books = c.books(&toks[..1]).await.unwrap();
        assert_eq!(books[0].best_bid().unwrap().price, 0.978);
        assert_eq!(books[0].best_ask().unwrap().price, 0.979);

        let h = c
            .price_history(yes, 1796727000, 1796731000, 10)
            .await
            .unwrap();
        assert_eq!(h.len(), 6);
        assert_eq!(h[0], (1796727010, 0.978));
        assert_eq!(h[2], (1796728212, 0.9785));

        assert!(c.book("nope").await.is_err());
    }

    #[tokio::test]
    async fn batches_are_chunked() {
        let f = fake::serve(|_, _, _| (200, json!({}))).await;
        let c = Clob::new(&f.url);
        let toks: Vec<String> = (0..501).map(|i| i.to_string()).collect();
        c.midpoints(&toks).await.unwrap();
        c.best_prices(&toks).await.unwrap();
        let sizes: Vec<usize> = f
            .log
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.2.as_array().unwrap().len())
            .collect();
        // midpoints: 500 + 1; prices: 250 tokens x 2 sides, twice, then 1 token x 2.
        assert_eq!(sizes, vec![500, 1, 500, 500, 2]);
    }

    #[tokio::test]
    async fn price_history_is_one_request_for_any_range() {
        let day = 86_400;
        let (from, to) = (1_000_000, 1_000_000 + 40 * day);
        // Like the API: startTs+endTs over 15 days is refused; startTs alone runs to "now".
        let f = fake::serve(move |_, path, _| {
            let s = query(path, "startTs");
            if path.contains("endTs") && query(path, "endTs") - s > HISTORY_WINDOW_SECS {
                return (400, json!({"error": "interval is too long"}));
            }
            (
                200,
                json!({"history": [{"t": to + day, "p": 0.7}, {"t": s, "p": 0.5}, {"t": s, "p": 0.5},
                                   {"t": s + day, "p": 0.6}]}),
            )
        })
        .await;
        let c = Clob::new(&f.url);

        let h = c.price_history("T", from, to, 60).await.unwrap();
        assert_eq!(
            h,
            vec![(from, 0.5), (from + day, 0.6)],
            "trimmed to range, sorted, deduped"
        );
        let short = c.price_history("T", from, from + 2 * day, 1).await.unwrap();
        assert_eq!(short.len(), 2);
        // Absurd ranges (e.g. 0..i64::MAX) are still a single request.
        c.price_history("T", 0, i64::MAX, 60).await.unwrap();

        let paths: Vec<String> = f.log.lock().unwrap().iter().map(|c| c.1.clone()).collect();
        assert_eq!(paths.len(), 3);
        assert!(!paths[0].contains("endTs") && paths[0].contains("fidelity=60"));
        assert_eq!(query(&paths[1], "endTs"), from + 2 * day);
        assert!(c.price_history("T", to, from, 60).await.unwrap().is_empty());
    }
}
