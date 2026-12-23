//! Candle helpers shared by venues, the app and desk-server.

use crate::Candle;

/// Bar length in seconds for the intervals Desk uses.
pub fn interval_secs(interval: &str) -> Option<i64> {
    Some(match interval {
        "1s" => 1,
        "1m" => 60,
        "3m" => 180,
        "5m" => 300,
        "15m" => 900,
        "30m" => 1_800,
        "1h" => 3_600,
        "2h" => 7_200,
        "4h" => 14_400,
        "8h" => 28_800,
        "12h" => 43_200,
        "1d" => 86_400,
        _ => return None,
    })
}

/// Venues that only emit a bar when something traded (Pacifica) leave holes; exchange charts
/// show those minutes as flat bars at the previous close. Fills holes between bars and after
/// the last one up to the last *closed* bar before `until` (unix s). Input sorted by time.
pub fn fill_gaps(candles: Vec<Candle>, step: i64, until: i64) -> Vec<Candle> {
    let (Some(first), Some(last)) = (candles.first(), candles.last()) else {
        return candles;
    };
    let mut t = first.time;
    let end = last.time.max(until.div_euclid(step) * step - step);
    let mut out = Vec::with_capacity(((end - t) / step + 1).max(0) as usize);
    let mut next = candles.into_iter().peekable();
    let mut close = 0.0;
    while t <= end {
        match next.peek() {
            Some(c) if c.time <= t => {
                let c = next.next().expect("peeked");
                t = c.time;
                close = c.close;
                out.push(c);
            }
            _ => {
                out.push(Candle {
                    time: t,
                    open: close,
                    high: close,
                    low: close,
                    close,
                    volume: 0.0,
                });
            }
        }
        t += step;
    }
    out
}

/// Splits `[from, to]` (unix s) into consecutive windows of at most `max_bars` bars, for venues
/// that cap bars per request. Windows touch (`b == next a`); duplicates are the caller's to drop.
pub fn windows(from: i64, to: i64, step: i64, max_bars: i64) -> Vec<(i64, i64)> {
    let span = step * max_bars.max(1);
    let mut out = vec![];
    let mut a = from;
    while a <= to {
        let b = (a + span - step).min(to);
        out.push((a, b));
        a = b + step;
    }
    out
}

/// Sorts by time and keeps the last bar per timestamp.
pub fn dedup(mut bars: Vec<Candle>) -> Vec<Candle> {
    bars.sort_by_key(|c| c.time);
    let mut out: Vec<Candle> = Vec::with_capacity(bars.len());
    for c in bars {
        match out.last_mut() {
            Some(l) if l.time == c.time => *l = c,
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_second_interval() {
        assert_eq!(interval_secs("1s"), Some(1));
    }

    #[test]
    fn windows_cover_range_within_cap() {
        assert_eq!(
            windows(0, 600, 60, 4),
            vec![(0, 180), (240, 420), (480, 600)]
        );
        assert_eq!(windows(0, 0, 60, 4), vec![(0, 0)]);
        assert!(windows(10, 0, 60, 4).is_empty());
        for (a, b) in windows(7, 1_000_000, 60, 2500) {
            assert!((b - a) / 60 < 2500);
        }
    }

    #[test]
    fn dedup_keeps_last_per_time() {
        let got = dedup(vec![bar(60, 2.0), bar(0, 1.0), bar(60, 3.0)]);
        assert_eq!(got.iter().map(|c| c.close).collect::<Vec<_>>(), [1.0, 3.0]);
    }

    fn bar(time: i64, close: f64) -> Candle {
        Candle {
            time,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 1.0,
        }
    }

    #[test]
    fn fills_holes_and_tail_with_flat_bars_at_previous_close() {
        let got = fill_gaps(vec![bar(0, 10.0), bar(180, 12.0)], 60, 330);
        let times: Vec<i64> = got.iter().map(|c| c.time).collect();
        assert_eq!(times, [0, 60, 120, 180, 240], "300 is still forming at 330");
        assert_eq!((got[1].open, got[1].high, got[1].volume), (10.0, 10.0, 0.0));
        assert_eq!(got[4].close, 12.0, "tail carries the last close");
        assert_eq!(got[3], bar(180, 12.0), "real bars untouched");
    }

    #[test]
    fn dense_or_empty_input_is_unchanged() {
        let dense = vec![bar(0, 1.0), bar(60, 2.0)];
        assert_eq!(fill_gaps(dense.clone(), 60, 100), dense);
        assert!(fill_gaps(vec![], 60, 1_000).is_empty());
    }
}
