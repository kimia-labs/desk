//! Candle helpers shared by venues, the app and desk-server.

use crate::Candle;

/// Bar length in seconds for the intervals Desk uses.
pub fn interval_secs(interval: &str) -> Option<i64> {
    Some(match interval {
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

#[cfg(test)]
mod tests {
    use super::*;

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
