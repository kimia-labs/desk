//! News feed (RSS + optional CryptoPanic) polled into a cache, and an on-demand calendar
//! (Phoenix earnings + market-hours overrides, prediction event ends).

mod parse;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use desk_model::{CalendarEvent, Error, NewsItem, PredictionEvent, Result};

pub use parse::tag_coins;

const FEEDS: &[(&str, &str)] = &[
    ("Decrypt", "https://decrypt.co/feed"),
    ("The Block", "https://www.theblock.co/rss.xml"),
    ("Cointelegraph", "https://cointelegraph.com/rss"),
];
const MAX_ITEMS: usize = 300;

pub struct Config {
    /// CryptoPanic developer token; None = RSS only.
    pub cryptopanic_token: Option<String>,
    pub phoenix_api: String,
    pub poll: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cryptopanic_token: None,
            phoenix_api: "https://perp-api.phoenix.trade".into(),
            poll: Duration::from_secs(120),
        }
    }
}

pub struct News {
    cfg: Config,
    http: reqwest::Client,
    items: Mutex<Vec<NewsItem>>,
}

fn backoff(errors: u32) -> Duration {
    Duration::from_secs(5u64 << errors.min(6)).min(Duration::from_secs(300))
}

impl News {
    pub fn new(cfg: Config) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("Desk/0.1")
            .timeout(Duration::from_secs(15))
            .build()
            .expect("reqwest client");
        Self {
            cfg,
            http,
            items: Mutex::new(vec![]),
        }
    }

    async fn get(&self, url: &str) -> Result<String> {
        // without_url: the CryptoPanic URL carries the token
        let net = |e: reqwest::Error| Error::Network(e.without_url().to_string());
        let r = self.http.get(url).send().await.map_err(net)?;
        let status = r.status().as_u16();
        let body = r.text().await.map_err(net)?;
        if status >= 400 {
            return Err(Error::Http {
                status,
                body: body.chars().take(200).collect(),
            });
        }
        Ok(body)
    }

    /// Fetch every source once. Errors only when all sources fail.
    pub async fn refresh(&self) -> Result<()> {
        let mut new = vec![];
        let mut last_err = None;
        for (name, url) in FEEDS {
            match self
                .get(url)
                .await
                .and_then(|b| parse::parse_rss(b.as_bytes(), name))
            {
                Ok(v) => new.extend(v),
                Err(e) => {
                    tracing::warn!(source = name, error = %e, "news feed failed");
                    last_err = Some(e);
                }
            }
        }
        if let Some(tok) = &self.cfg.cryptopanic_token {
            let url = format!(
                "https://cryptopanic.com/api/developer/v2/posts/?auth_token={tok}&public=true"
            );
            match self
                .get(&url)
                .await
                .and_then(|b| parse::parse_cryptopanic(&b))
            {
                Ok(v) => new.extend(v),
                Err(e) => {
                    tracing::warn!(source = "cryptopanic", error = %e, "news feed failed");
                    last_err = Some(e);
                }
            }
        }
        if new.is_empty()
            && let Some(e) = last_err
        {
            return Err(e);
        }
        parse::merge(&mut self.items.lock().unwrap(), new, MAX_ITEMS);
        Ok(())
    }

    /// Poll forever; failures back off.
    pub async fn run(&self) {
        let mut errors = 0;
        loop {
            match self.refresh().await {
                Ok(()) => errors = 0,
                Err(e) => {
                    errors += 1;
                    tracing::warn!(error = %e, "news refresh failed");
                }
            }
            let wait = if errors == 0 {
                self.cfg.poll
            } else {
                backoff(errors)
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Cached items, newest first; `coin` keeps only items tagged with it.
    pub fn news(&self, coin: Option<&str>) -> Vec<NewsItem> {
        let items = self.items.lock().unwrap();
        items
            .iter()
            .filter(|n| coin.is_none_or(|c| n.coins.iter().any(|x| x.eq_ignore_ascii_case(c))))
            .cloned()
            .collect()
    }

    /// Events with `from <= at <= to` (unix ms), soonest first. A failed source is skipped.
    // shortcut: fetches Phoenix on every call, add a cache if a widget polls it often
    pub async fn calendar(
        &self,
        from: i64,
        to: i64,
        predictions: &[PredictionEvent],
    ) -> Vec<CalendarEvent> {
        let mut out = parse::resolutions(predictions);
        match self.phoenix_calendar().await {
            Ok(v) => out.extend(v),
            Err(e) => tracing::warn!(error = %e, "phoenix calendar failed"),
        }
        out.retain(|e| (from..=to).contains(&e.at));
        out.sort_by_key(|e| e.at);
        out
    }

    async fn phoenix_calendar(&self) -> Result<Vec<CalendarEvent>> {
        let body = self
            .get(&format!(
                "{}/v1/view/exchange/markets",
                self.cfg.phoenix_api
            ))
            .await?;
        let markets: Vec<parse::PxMarket> =
            serde_json::from_str(&body).map_err(|e| Error::Decode(format!("markets: {e}")))?;
        let mut out = parse::earnings(&markets);
        // many markets share one schedule file: fetch each once
        let mut cals: HashMap<&str, (&str, Vec<String>)> = HashMap::new();
        for m in &markets {
            if let Some(c) = &m.metadata.calendar {
                let e = cals.entry(&c.id).or_insert((&c.calendar_uri, vec![]));
                e.1.push(m.symbol.clone());
            }
        }
        for (id, (uri, symbols)) in cals {
            match self
                .get(uri)
                .await
                .and_then(|b| parse::market_hours(&b, &symbols))
            {
                Ok(v) => out.extend(v),
                Err(e) => tracing::warn!(calendar = id, error = %e, "market calendar failed"),
            }
        }
        Ok(out)
    }
}
