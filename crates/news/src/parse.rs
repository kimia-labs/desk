//! Pure parsers: feed bytes / JSON → model types. No I/O, fixture-tested.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate};
use desk_model::{CalendarEvent, CalendarKind, Error, NewsItem, PredictionEvent, Result};
use serde::Deserialize;

/// (ticker, names). Ticker matches only in caps (so "hype"/"link" prose doesn't); names any case.
const COINS: &[(&str, &[&str])] = &[
    ("BTC", &["bitcoin"]),
    ("ETH", &["ethereum", "ether"]),
    ("SOL", &["solana"]),
    ("JUP", &["jupiter"]),
    ("HYPE", &["hyperliquid"]),
    ("XRP", &["ripple"]),
    ("BNB", &[]),
    ("DOGE", &["dogecoin"]),
    ("ADA", &["cardano"]),
    ("AVAX", &["avalanche"]),
    ("LINK", &["chainlink"]),
    ("SUI", &[]),
    ("LTC", &["litecoin"]),
    ("TRX", &["tron"]),
    ("ZEC", &["zcash"]),
    ("JTO", &["jito"]),
];

pub fn tag_coins(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    COINS
        .iter()
        .filter(|(t, names)| {
            words
                .iter()
                .any(|w| w == t || names.iter().any(|n| w.eq_ignore_ascii_case(n)))
        })
        .map(|(t, _)| t.to_string())
        .collect()
}

pub fn parse_rss(body: &[u8], source: &str) -> Result<Vec<NewsItem>> {
    let feed = feed_rs::parser::parse(body).map_err(|e| Error::Decode(format!("{source}: {e}")))?;
    Ok(feed
        .entries
        .into_iter()
        .filter_map(|e| {
            let title = e.title?.content.trim().to_string();
            // utm params differ per fetch; strip so the id stays stable
            let url = e.links.first()?.href.split('?').next()?.to_string();
            Some(NewsItem {
                id: url.clone(),
                source: source.into(),
                coins: tag_coins(&title),
                title,
                url,
                published_at: e.published.or(e.updated)?.timestamp().as_millisecond(),
            })
        })
        .collect())
}

#[derive(Deserialize)]
struct CpResp {
    results: Vec<CpPost>,
}

#[derive(Deserialize)]
struct CpPost {
    id: u64,
    title: String,
    published_at: String,
    #[serde(default)]
    slug: String,
    url: Option<String>,
    // v1 = currencies, v2 = instruments
    #[serde(default, alias = "instruments")]
    currencies: Vec<CpCode>,
}

#[derive(Deserialize)]
struct CpCode {
    code: String,
}

pub fn parse_cryptopanic(body: &str) -> Result<Vec<NewsItem>> {
    let r: CpResp =
        serde_json::from_str(body).map_err(|e| Error::Decode(format!("cryptopanic: {e}")))?;
    Ok(r.results
        .into_iter()
        .filter_map(|p| {
            let mut coins = tag_coins(&p.title);
            for c in p.currencies {
                if !coins.contains(&c.code) {
                    coins.push(c.code);
                }
            }
            Some(NewsItem {
                id: format!("cryptopanic:{}", p.id),
                source: "CryptoPanic".into(),
                url: p
                    .url
                    .unwrap_or_else(|| format!("https://cryptopanic.com/news/{}/{}", p.id, p.slug)),
                published_at: DateTime::parse_from_rfc3339(&p.published_at)
                    .ok()?
                    .timestamp_millis(),
                title: p.title,
                coins,
            })
        })
        .collect())
}

#[derive(Deserialize)]
pub struct PxMarket {
    pub symbol: String,
    #[serde(default)]
    pub metadata: PxMeta,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PxMeta {
    #[serde(default)]
    earnings_dates_v2: Vec<PxEarn>,
    pub calendar: Option<PxCal>,
}

#[derive(Deserialize)]
struct PxEarn {
    date: String,
    time: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PxCal {
    pub id: String,
    pub calendar_uri: String,
}

/// `YYYY-MM-DD` → unix ms at 00:00 UTC.
fn day_ms(date: &str) -> Option<i64> {
    Some(
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?
            .and_utc()
            .timestamp_millis(),
    )
}

pub fn earnings(markets: &[PxMarket]) -> Vec<CalendarEvent> {
    markets
        .iter()
        .flat_map(|m| {
            m.metadata.earnings_dates_v2.iter().filter_map(|e| {
                let when = match e.time.as_deref() {
                    Some("bmo") => " (before open)",
                    Some("amc") => " (after close)",
                    _ => "",
                };
                Some(CalendarEvent {
                    id: format!("earnings:{}:{}", m.symbol, e.date),
                    kind: CalendarKind::Earnings,
                    title: format!("{} earnings{when}", m.symbol),
                    symbols: vec![m.symbol.clone()],
                    at: day_ms(&e.date)?,
                    source: "Phoenix".into(),
                })
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct Range {
    end: String,
}

type Day = HashMap<String, Vec<Range>>;

#[derive(Deserialize)]
struct PxSchedule {
    id: String,
    weekly_schedule: HashMap<String, Day>,
    #[serde(default)]
    date_overrides: HashMap<String, Day>,
}

/// Override days → closed / early close vs the regular Monday session. Times are ET.
pub fn market_hours(body: &str, symbols: &[String]) -> Result<Vec<CalendarEvent>> {
    let s: PxSchedule =
        serde_json::from_str(body).map_err(|e| Error::Decode(format!("calendar: {e}")))?;
    // equities name the main session CASH_SESSION, commodities active_hours
    let first_end = |d: &Day, k: &str| {
        let e = d.get(k)?.first()?.end.as_str();
        Some(if e == "00:00:00" { "24:00:00" } else { e }.to_string())
    };
    let Some(mon) = s.weekly_schedule.get("Mon") else {
        return Ok(vec![]);
    };
    let Some((key, regular)) = ["CASH_SESSION", "active_hours"]
        .into_iter()
        .find_map(|k| Some((k, first_end(mon, k)?)))
    else {
        return Ok(vec![]);
    };
    let label = s.id.replace('_', " ");
    let mut out: Vec<CalendarEvent> = s
        .date_overrides
        .iter()
        .filter_map(|(date, day)| {
            let title = match first_end(day, key) {
                None => format!("{label}: closed"),
                Some(end) if end < regular => {
                    format!("{label}: early close {} ET", end.get(..5).unwrap_or(&end))
                }
                Some(_) => return None,
            };
            Some(CalendarEvent {
                id: format!("hours:{}:{date}", s.id),
                kind: CalendarKind::MarketHours,
                title,
                symbols: symbols.to_vec(),
                at: day_ms(date)?,
                source: "Phoenix".into(),
            })
        })
        .collect();
    out.sort_by_key(|e| e.at);
    Ok(out)
}

pub fn resolutions(events: &[PredictionEvent]) -> Vec<CalendarEvent> {
    events
        .iter()
        .map(|e| CalendarEvent {
            id: format!("resolution:{}", e.id),
            kind: CalendarKind::Resolution,
            title: e.title.clone(),
            symbols: vec![],
            at: e.ends_at,
            source: "Jupiter Predict".into(),
        })
        .collect()
}

/// Dedupe by id and title (same story via RSS + CryptoPanic), newest first, capped.
pub fn merge(items: &mut Vec<NewsItem>, new: Vec<NewsItem>, cap: usize) {
    items.extend(new);
    items.sort_by_key(|n| std::cmp::Reverse(n.published_at));
    let (mut ids, mut titles) = (HashSet::new(), HashSet::new());
    items.retain(|n| ids.insert(n.id.clone()) & titles.insert(n.title.to_lowercase()));
    items.truncate(cap);
}
