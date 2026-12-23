use desk_model::{CalendarKind, NewsItem, PredictionEvent};

use crate::parse::*;
use crate::{Config, News};

fn fx(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn tags_tickers_in_caps_names_any_case() {
    assert_eq!(tag_coins("Bitcoin and $SOL rally"), ["BTC", "SOL"]);
    assert_eq!(tag_coins("ETHEREUM dips; solana flat"), ["ETH", "SOL"]);
    // prose words that are also tickers stay untagged
    assert!(tag_coins("AI hype fades, link in bio").is_empty());
    assert!(tag_coins("Solanart").is_empty());
}

#[test]
fn rss_feeds_parse() {
    for (file, source) in [
        ("decrypt.xml", "Decrypt"),
        ("theblock.xml", "The Block"),
        ("cointelegraph.xml", "Cointelegraph"),
    ] {
        let items = parse_rss(fx(file).as_bytes(), source).unwrap();
        assert_eq!(items.len(), 2, "{file}");
        for n in &items {
            assert_eq!(n.source, source);
            assert!(
                n.url.starts_with("https://") && !n.url.contains('?'),
                "{}",
                n.url
            );
            assert!(n.published_at > 1_700_000_000_000);
            assert!(!n.title.is_empty() && !n.title.contains("CDATA"));
        }
    }
    let d = parse_rss(fx("decrypt.xml").as_bytes(), "Decrypt").unwrap();
    assert_eq!(d[0].coins, ["BTC"]);
    assert_eq!(d[1].coins, ["ETH"]);
    assert!(
        d[1].title.starts_with("'Fire"),
        "entities decoded: {}",
        d[1].title
    );
}

#[test]
fn cryptopanic_parses_v1_and_v2_codes() {
    let items = parse_cryptopanic(&fx("cryptopanic.json")).unwrap();
    assert_eq!(items[0].coins, ["SOL"]);
    assert_eq!(
        items[0].url,
        "https://cryptopanic.com/news/101/solana-etf-inflows"
    );
    assert_eq!(items[0].source, "CryptoPanic");
    assert_eq!(items[1].coins, ["BTC"]);
}

fn item(id: &str, title: &str, at: i64) -> NewsItem {
    NewsItem {
        id: id.into(),
        source: "x".into(),
        title: title.into(),
        url: id.into(),
        coins: vec![],
        published_at: at,
    }
}

#[test]
fn merge_dedupes_newest_first_capped() {
    let mut items = vec![item("a", "A", 1)];
    merge(
        &mut items,
        vec![item("a", "A", 1), item("b", "a", 5), item("c", "C", 3)],
        2,
    );
    // "b" wins title "a" over older "a"; cap drops the rest
    let ids: Vec<_> = items.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["b", "c"]);
}

#[test]
fn phoenix_earnings_and_hours() {
    let markets: Vec<PxMarket> = serde_json::from_str(&fx("phoenix_markets.json")).unwrap();
    let e = earnings(&markets);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].title, "PANW earnings (after close)");
    assert_eq!(e[0].kind, CalendarKind::Earnings);
    assert_eq!(e[0].at, 1_802_736_000_000); // 2027-02-16 UTC

    let h = market_hours(&fx("us_equities_calendar.json"), &["SPY".into()]).unwrap();
    let titles: Vec<_> = h.iter().map(|e| e.title.as_str()).collect();
    // 06-18 is a regular day → skipped
    assert_eq!(
        titles,
        [
            "us equities extended: closed",
            "us equities extended: early close 13:00 ET"
        ]
    );
    assert_eq!(h[0].symbols, ["SPY"]);

    for odd in ["1", "12:3é"] {
        let day = |end| format!(r#"{{"CASH_SESSION":[{{"start":"0","end":"{end}"}}]}}"#);
        let body = format!(
            r#"{{"id":"x","weekly_schedule":{{"Mon":{}}},"date_overrides":{{"2026-07-03":{}}}}}"#,
            day("16:00:00"),
            day(odd)
        );
        let h = market_hours(&body, &[]).unwrap();
        assert_eq!(h[0].title, format!("x: early close {odd} ET"));
    }
}

#[test]
fn resolutions_from_predictions() {
    let ev = PredictionEvent {
        id: "e1".into(),
        title: "Fed cut?".into(),
        category: "macro".into(),
        ends_at: 42,
        volume_usd: 0.0,
        source: "polymarket".into(),
        outcomes: vec![],
    };
    let r = resolutions(&[ev]);
    assert_eq!(r[0].kind, CalendarKind::Resolution);
    assert_eq!((r[0].id.as_str(), r[0].at), ("resolution:e1", 42));
}

#[tokio::test]
#[ignore = "live network"]
async fn live_feeds_and_calendar() {
    let n = News::new(Config::default());
    n.refresh().await.unwrap();
    assert!(!n.news(None).is_empty());
    let now = chrono::Utc::now().timestamp_millis();
    let cal = n.calendar(now, now + 400 * 86_400_000, &[]).await;
    assert!(!cal.is_empty());
}
