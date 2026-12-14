use desk_model::Pubkey;

const MAX_ID: usize = 64;
/// CoinGecko wallet-trade cursors run near 400 chars, so the spec's 256 would reject real ones.
const MAX_CURSOR: usize = 512;
const MAX_QUERY_CHARS: usize = 64;
const MAX_BATCH: usize = 50;

/// A Solana address: base58 that decodes to exactly 32 bytes.
pub fn address(s: &str) -> bool {
    Pubkey::from_base58(s).is_ok()
}

/// A CoinGecko id (coin, dex, exchange, category, rwa): `^[a-z0-9_-]{1,64}$`.
pub fn id(s: &str) -> bool {
    (1..=MAX_ID).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// An opaque upstream page cursor: base64url with optional `=` padding.
#[cfg_attr(not(test), expect(dead_code, reason = "slice 20"))]
pub fn cursor(s: &str) -> bool {
    (1..=MAX_CURSOR).contains(&s.len())
        && s.trim_end_matches('=')
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A free-text search; it only ever travels as a query value, never in a path.
pub fn query(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_QUERY_CHARS
}

/// `from`/`to` must come together; `from` alone means "until now".
#[cfg_attr(not(test), expect(dead_code, reason = "slice 20"))]
pub fn time_range(
    from: Option<i64>,
    to: Option<i64>,
    now: i64,
) -> Result<Option<(i64, i64)>, &'static str> {
    let range = match (from, to) {
        (None, None) => return Ok(None),
        (None, Some(_)) => return Err("to needs from"),
        (Some(from), to) => (from, to.unwrap_or(now)),
    };
    if range.0 > range.1 {
        return Err("from is after to");
    }
    Ok(Some(range))
}

/// A comma-separated list of 1..=50 items that all pass `item`.
pub fn batch(csv: &str, item: fn(&str) -> bool) -> Option<Vec<&str>> {
    let items: Vec<&str> = csv.split(',').collect();
    let fits = items.len() <= MAX_BATCH && items.iter().all(|s| item(s));
    fits.then_some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_requires_32_byte_base58() {
        let base58_31 = "1".repeat(31);
        let base58_33 = "1".repeat(33);
        for bad in ["", "../key", &base58_31, &base58_33] {
            assert!(!address(bad), "{bad:?} must fail");
        }
        assert!(address("So11111111111111111111111111111111111111112"));
    }

    #[test]
    fn id_pattern() {
        for good in [
            "bitcoin",
            "pump-fun",
            "binance_futures",
            "a",
            &"a".repeat(64),
        ] {
            assert!(id(good), "{good:?} must pass");
        }
        for bad in ["Bitcoin", "a b", "a.b", &"a".repeat(65)] {
            assert!(!id(bad), "{bad:?} must fail");
        }
    }

    #[test]
    fn traversal_inputs_rejected() {
        for bad in ["../key", "a?x=1", "a/b", "%2e%2e", ""] {
            assert!(!address(bad), "address {bad:?}");
            assert!(!id(bad), "id {bad:?}");
        }
    }

    #[test]
    fn cursor_base64url_max_512() {
        assert!(cursor("eyJidCI6IjIwMjUifQ"));
        assert!(cursor("eyJ-_w=="));
        assert!(cursor(&"A".repeat(512)));
        for bad in ["", "a/b", "a+b", "a?x=1", "../key", &"A".repeat(513)] {
            assert!(!cursor(bad), "{bad:?} must fail");
        }
    }

    #[test]
    fn query_max_64() {
        assert!(query("fartcoin"));
        assert!(query(&"é".repeat(64)));
        assert!(!query(""));
        assert!(!query(&"a".repeat(65)));
    }

    #[test]
    fn from_to_both_or_neither() {
        let now = 1_000;
        assert_eq!(time_range(None, None, now), Ok(None));
        assert_eq!(time_range(Some(10), Some(20), now), Ok(Some((10, 20))));
        assert_eq!(time_range(Some(10), None, now), Ok(Some((10, now))));
        assert!(time_range(None, Some(20), now).is_err());
        assert!(time_range(Some(20), Some(10), now).is_err());
    }

    #[test]
    fn batch_caps() {
        let mint = "So11111111111111111111111111111111111111112";
        let fifty = vec![mint; 50].join(",");
        assert_eq!(batch(&fifty, address).map(|v| v.len()), Some(50));
        assert!(batch(&format!("{fifty},{mint}"), address).is_none());
        assert!(batch("", address).is_none());
        assert!(batch(&format!("{mint},../key"), address).is_none());
        assert_eq!(batch("bitcoin,solana", id), Some(vec!["bitcoin", "solana"]));
    }
}
