//! Stream protocol, client → server. Server → client frames are JSON arrays of `StreamEvent`.
//!
//! `{"op":"set","subs":[<Sub>...]}` replaces the session's whole subscription set (same
//! `Sub` shape the desktop app uses). Status events need no subscription.

use std::collections::HashSet;

use desk_model::VenueId;
use desk_wire::Sub;
use serde::Deserialize;

use super::rest::MAX_SYMBOL_LEN;
use crate::history::interval_secs;
use crate::hub::Topic;

/// Most topics one session may hold.
pub const MAX_TOPICS: usize = 256;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ClientMsg {
    Set { subs: Vec<Sub> },
}

/// Parse and validate one client message into the session's new topic set.
pub fn parse(text: &str, venues: &[VenueId]) -> Result<HashSet<Topic>, String> {
    let ClientMsg::Set { subs } =
        serde_json::from_str(text).map_err(|e| format!("bad message: {e}"))?;
    let topics: HashSet<Topic> = subs.iter().map(Topic::from_sub).collect();
    if topics.len() > MAX_TOPICS {
        return Err(format!("at most {MAX_TOPICS} subscriptions"));
    }
    for t in &topics {
        validate(t, venues)?;
    }
    Ok(topics)
}

fn validate(t: &Topic, venues: &[VenueId]) -> Result<(), String> {
    let symbol = match t {
        Topic::Ticker { symbol, .. }
        | Topic::Book { symbol, .. }
        | Topic::Merged { symbol }
        | Topic::Candles { symbol, .. }
        | Topic::Trades { symbol, .. } => symbol,
    };
    if symbol.is_empty() || symbol.len() > MAX_SYMBOL_LEN {
        return Err("bad symbol".into());
    }
    if let Topic::Candles { interval, .. } = t
        && interval_secs(interval).is_none()
    {
        return Err(format!("bad interval {interval}"));
    }
    match t.venue() {
        Some(v) if !venues.contains(&v) => Err(format!("venue {} not served", v.as_str())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VENUES: [VenueId; 2] = [VenueId::Pacifica, VenueId::Phoenix];

    #[test]
    fn parses_the_app_sub_shapes() {
        let msg = r#"{"op":"set","subs":[
            {"type":"ticker","venue":"pacifica","symbol":"SOL"},
            {"type":"book","venue":"merged","symbol":"BTC","depth":20},
            {"type":"candles","venue":"phoenix","symbol":"SOL","interval":"1m"},
            {"type":"ticker","venue":"pacifica","symbol":"SOL"}
        ]}"#;
        let topics = parse(msg, &VENUES).unwrap();
        assert_eq!(topics.len(), 3, "duplicates collapse");
        assert!(topics.contains(&Topic::Merged {
            symbol: "BTC".into()
        }));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse("not json", &VENUES).is_err());
        assert!(parse(r#"{"op":"nope"}"#, &VENUES).is_err());
        let jup =
            r#"{"op":"set","subs":[{"type":"ticker","venue":"jupiter_predict","symbol":"X"}]}"#;
        assert!(parse(jup, &VENUES).is_err(), "venue not served");
        let iv = r#"{"op":"set","subs":[{"type":"candles","venue":"phoenix","symbol":"SOL","interval":"7m"}]}"#;
        assert!(parse(iv, &VENUES).is_err());
        let long = format!(
            r#"{{"op":"set","subs":[{{"type":"ticker","venue":"phoenix","symbol":"{}"}}]}}"#,
            "X".repeat(65)
        );
        assert!(parse(&long, &VENUES).is_err());
    }

    #[test]
    fn caps_the_topic_count() {
        let subs: Vec<String> = (0..=MAX_TOPICS)
            .map(|i| format!(r#"{{"type":"ticker","venue":"phoenix","symbol":"M{i}"}}"#))
            .collect();
        let msg = format!(r#"{{"op":"set","subs":[{}]}}"#, subs.join(","));
        assert!(parse(&msg, &VENUES).is_err());
    }
}
