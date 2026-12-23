//! CoinGecko request pacing (token bucket per minute) and the daily credit meter.
//! Separate from the venue limiters: a CoinGecko 429 only slows CoinGecko callers.

use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Datelike, Months, NaiveDate};
use desk_model::{Error, Result};
use tokio::time::Instant;

const CAPACITY: f64 = 40.0;
/// Poll and System leave this many tokens for Interactive.
const BACKGROUND_RESERVE: f64 = 15.0;
/// The client gives up at `LOAD_TIMEOUT_MS`, so waiting longer is wasted.
const MAX_WAIT: Duration = Duration::from_secs(20);

const DAY_SECS: i64 = 86_400;
const WS_MESSAGE_CREDITS: f64 = 0.1;
/// Day-budget shares, indexed by `Class`.
const SHARES: [f64; 3] = [0.40, 0.35, 0.25];

/// Credits per minute per feature at the spec's cadences (spec §9.1).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "budget table, checked by tests")
)]
pub const BUDGET: &[(&str, f64)] = &[
    ("Ticker poller", 4.0),
    ("Chart", 6.0),
    ("Tape", 6.0),
    ("Pressure", 6.0),
    ("Launch recorder", 2.0),
    ("Derivatives", 3.2),
    ("Token research", 3.0),
    ("Graduation radar", 3.0),
    ("Launch enrichment", 6.0),
    ("Whale + smart money", 4.0),
    ("RWA", 1.0),
    ("Trending", 1.0),
    ("Screener", 1.0),
    ("Virtuals", 1.0),
    ("LP / wallet / news", 2.0),
    ("Seed markets", 0.3),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// One-shot user actions: search, opening a token, wallet lookup.
    Interactive,
    /// Widget polling (`x-desk-prio: poll`).
    Poll,
    /// Ticker poller, recorders, streams, backfill.
    System,
}

pub struct Limiter {
    refill_per_sec: f64,
    bucket: Mutex<(f64, Instant)>,
    cooldown_until: Mutex<Instant>,
}

impl Limiter {
    pub fn new(rpm: u32) -> Self {
        let now = Instant::now();
        Self {
            refill_per_sec: f64::from(rpm) / 60.0,
            bucket: Mutex::new((CAPACITY, now)),
            cooldown_until: Mutex::new(now),
        }
    }

    /// Takes one token. During a cooldown Interactive fails fast; Poll and System wait.
    pub async fn acquire(&self, class: Class) -> Result<()> {
        let give_up = Instant::now() + MAX_WAIT;
        loop {
            let cooldown = self.cooldown_left();
            if class == Class::Interactive && !cooldown.is_zero() {
                return Err(rate_limited(cooldown));
            }
            let wait = if cooldown.is_zero() {
                match self.try_take(class) {
                    None => return Ok(()),
                    Some(wait) => wait,
                }
            } else {
                cooldown
            };
            let now = Instant::now();
            if now >= give_up {
                return Err(rate_limited(wait));
            }
            tokio::time::sleep(wait.min(give_up - now)).await;
        }
    }

    /// After a 429: no token is handed out until `wait` has passed.
    pub fn cooldown(&self, wait: Duration) {
        let mut until = self.cooldown_until.lock().unwrap();
        *until = (*until).max(Instant::now() + wait);
    }

    #[cfg(test)]
    pub fn tokens(&self) -> f64 {
        self.refill(&mut self.bucket.lock().unwrap())
    }

    fn cooldown_left(&self) -> Duration {
        self.cooldown_until
            .lock()
            .unwrap()
            .saturating_duration_since(Instant::now())
    }

    /// `None` when a token was taken, else how long until one is free for `class`.
    fn try_take(&self, class: Class) -> Option<Duration> {
        let floor = match class {
            Class::Interactive => 0.0,
            Class::Poll | Class::System => BACKGROUND_RESERVE,
        };
        let mut bucket = self.bucket.lock().unwrap();
        let tokens = self.refill(&mut bucket);
        if tokens - 1.0 >= floor {
            bucket.0 -= 1.0;
            return None;
        }
        Some(Duration::from_secs_f64(
            (floor + 1.0 - tokens) / self.refill_per_sec,
        ))
    }

    fn refill(&self, bucket: &mut (f64, Instant)) -> f64 {
        let now = Instant::now();
        let elapsed = now.duration_since(bucket.1).as_secs_f64();
        *bucket = (
            (bucket.0 + elapsed * self.refill_per_sec).min(CAPACITY),
            now,
        );
        bucket.0
    }
}

fn rate_limited(wait: Duration) -> Error {
    Error::RateLimited {
        retry_after_ms: wait.as_millis() as u64,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MeterState {
    Open,
    /// Every route serves stale cache only until then: UTC midnight, or the 1st of next month
    /// once the plan's credits are gone.
    Exhausted {
        retry_after_ms: u64,
    },
}

/// Credits spent per UTC day; times are unix seconds from the caller.
/// ponytail: no "degraded" tier (class shares + hidden-pause carry load); add if `/health` hits cap.
pub struct Meter {
    /// `CG_DAILY_CREDITS`; the whole budget until `/key` has answered once.
    cap: f64,
    budget: f64,
    spent: [f64; 3],
    /// Spend `/key` reports for today; covers other keys, probes and restarts.
    remote_spent: f64,
    /// `/key` monthly use at today's first sync.
    used_at_day_start: Option<u64>,
    /// The plan's credits per calendar month, and what is left of them this month.
    plan: Option<f64>,
    month_left: Option<f64>,
    day: i64,
}

impl Meter {
    pub fn new(cap: f64) -> Self {
        Self {
            cap,
            budget: cap,
            spent: [0.0; 3],
            remote_spent: 0.0,
            used_at_day_start: None,
            plan: None,
            month_left: None,
            day: 0,
        }
    }

    pub fn spend(&mut self, class: Class, credits: f64, now: i64) {
        self.roll_to(now);
        self.spent[class as usize] += credits;
        self.month_left = self.month_left.map(|left| (left - credits).max(0.0));
    }

    pub fn ws_message(&mut self, now: i64) {
        self.spend(Class::System, WS_MESSAGE_CREDITS, now);
    }

    /// Re-seeds from `/key`: today's spend is the larger of the local count and the account's;
    /// the budget spreads the month's remaining credits (today's included) to the month's end.
    pub fn sync(&mut self, monthly_used: u64, remaining: u64, now: i64) {
        self.roll_to(now);
        let mut day_start = *self.used_at_day_start.get_or_insert(monthly_used);
        if monthly_used < day_start {
            // CoinGecko's month turned over during our day
            day_start = 0;
            self.used_at_day_start = Some(0);
        }
        let today = monthly_used - day_start;
        self.remote_spent = today as f64;
        self.plan = Some((monthly_used + remaining) as f64);
        self.month_left = Some(remaining as f64);
        self.budget = daily_budget((remaining + today) as f64, self.cap, now);
    }

    pub fn budget(&self) -> f64 {
        self.budget
    }

    pub fn spent_today(&mut self, now: i64) -> f64 {
        self.roll_to(now);
        self.spent.iter().sum::<f64>().max(self.remote_spent)
    }

    pub fn state(&mut self, now: i64) -> MeterState {
        if self.spent_today(now) < self.budget {
            return MeterState::Open;
        }
        MeterState::Exhausted {
            retry_after_ms: self.wait(now).as_millis() as u64,
        }
    }

    /// `RateLimited` until credits are back once `class` is over its share.
    pub fn check(&mut self, class: Class, now: i64) -> Result<()> {
        if self.allows(class, now) {
            return Ok(());
        }
        Err(rate_limited(self.wait(now)))
    }

    /// False once `class` used its share of the day, or the whole budget is gone.
    pub fn allows(&mut self, class: Class, now: i64) -> bool {
        self.state(now) == MeterState::Open
            && self.spent[class as usize] < self.budget * SHARES[class as usize]
    }

    /// Until UTC midnight, or the 1st when the month has no credits left.
    fn wait(&self, now: i64) -> Duration {
        let until = match self.month_left {
            Some(left) if left < 1.0 => month_end(now),
            _ => (utc_day(now) + 1) * DAY_SECS,
        };
        Duration::from_secs((until - now) as u64)
    }

    /// A new day re-spreads what is left, so a failed `/key` sync can't stretch an old budget.
    fn roll_to(&mut self, now: i64) {
        let day = utc_day(now);
        if day == self.day {
            return;
        }
        let is_same_month = month_end(self.day * DAY_SECS) == month_end(now);
        let left = if is_same_month {
            self.month_left
        } else {
            self.plan
        };
        *self = Self {
            budget: left.map_or(self.cap, |left| daily_budget(left, self.cap, now)),
            plan: self.plan,
            month_left: left,
            day,
            ..Self::new(self.cap)
        };
    }
}

/// The day's budget: the month's remaining credits spread to its end, capped at `cap`.
pub fn daily_budget(remaining: f64, cap: f64, now: i64) -> f64 {
    let days = (month_end(now) - utc_day(now) * DAY_SECS) / DAY_SECS;
    (remaining / days as f64).min(cap)
}

/// 00:00 UTC on the 1st of next month. `/key` has no reset time; CoinGecko's pricing page says
/// credits reset on the 1st of each calendar month, whatever the billing date.
fn month_end(now: i64) -> i64 {
    let today = DateTime::from_timestamp(now, 0).unwrap_or_default();
    let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or_default();
    (first + Months::new(1))
        .and_time(chrono::NaiveTime::MIN)
        .and_utc()
        .timestamp()
}

fn utc_day(now: i64) -> i64 {
    now.div_euclid(DAY_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    /// 2026-12-09T12:00Z.
    const NOON: i64 = 20_796 * DAY_SECS + DAY_SECS / 2;

    async fn drain_to(limiter: &Limiter, tokens: f64) {
        while limiter.tokens() > tokens {
            limiter.acquire(Class::Interactive).await.unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn bucket_refills_at_rpm() {
        let limiter = Limiter::new(450);
        let start = Instant::now();
        for _ in 0..40 {
            limiter.acquire(Class::Interactive).await.unwrap();
        }
        assert_eq!(start.elapsed(), Duration::ZERO);
        limiter.acquire(Class::Interactive).await.unwrap();
        let waited = start.elapsed().as_secs_f64();
        assert!((waited - 60.0 / 450.0).abs() < 0.005, "waited {waited}s");
    }

    #[tokio::test(start_paused = true)]
    async fn background_keeps_interactive_reserve() {
        let limiter = Limiter::new(450);
        drain_to(&limiter, 15.0).await;
        for class in [Class::Poll, Class::System] {
            let attempt = timeout(Duration::from_millis(50), limiter.acquire(class)).await;
            assert!(attempt.is_err(), "{class:?} must wait");
        }
        let start = Instant::now();
        limiter.acquire(Class::Interactive).await.unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn cooldown_fails_interactive_fast() {
        let limiter = Limiter::new(450);
        limiter.cooldown(Duration::from_secs(30));
        let Err(Error::RateLimited { retry_after_ms }) = limiter.acquire(Class::Interactive).await
        else {
            panic!("interactive must fail fast");
        };
        assert!(
            (29_900..=30_000).contains(&retry_after_ms),
            "{retry_after_ms}"
        );
        let poll = timeout(Duration::from_secs(10), limiter.acquire(Class::Poll)).await;
        assert!(poll.is_err(), "poll must wait out the cooldown");
    }

    #[test]
    fn class_over_share_goes_cache_only() {
        let mut meter = Meter::new(1_000.0);
        meter.spend(Class::Poll, 351.0, NOON);
        assert!(!meter.allows(Class::Poll, NOON));
        assert!(meter.allows(Class::Interactive, NOON));
        let half_day_ms = (DAY_SECS / 2 * 1000) as u64;
        assert!(matches!(
            meter.check(Class::Poll, NOON),
            Err(Error::RateLimited { retry_after_ms }) if retry_after_ms == half_day_ms
        ));
    }

    #[test]
    fn exhausted_when_total_reached() {
        let mut meter = Meter::new(1_000.0);
        meter.spend(Class::Interactive, 400.0, NOON);
        meter.spend(Class::Poll, 350.0, NOON);
        assert_eq!(meter.state(NOON), MeterState::Open);
        meter.spend(Class::System, 250.0, NOON);
        let half_day_ms = (DAY_SECS / 2 * 1000) as u64;
        assert_eq!(
            meter.state(NOON),
            MeterState::Exhausted {
                retry_after_ms: half_day_ms
            }
        );
        assert!(!meter.allows(Class::Interactive, NOON));
    }

    #[test]
    fn key_seeding_takes_max_of_local_and_remote() {
        let mut meter = Meter::new(1_000.0);
        meter.spend(Class::Interactive, 300.0, NOON);
        meter.sync(1_000, 1_000_000, NOON);
        meter.sync(1_500, 999_500, NOON);
        assert_eq!(meter.spent_today(NOON), 500.0);
        meter.spend(Class::Poll, 500.0, NOON);
        assert_eq!(meter.spent_today(NOON), 800.0);
    }

    fn at(date: &str) -> i64 {
        DateTime::parse_from_rfc3339(date).unwrap().timestamp()
    }

    #[test]
    fn budget_spreads_to_the_end_of_the_month_we_are_in() {
        let mut meter = Meter::new(20_000.0);
        meter.sync(450_000, 50_000, at("2026-12-22T09:00:00Z"));
        assert_eq!(meter.budget(), 5_000.0, "10 days left, today included");
        for (day, days) in [
            ("2026-12-31T23:59:00Z", 1.0),
            ("2027-01-01T00:00:00Z", 31.0),
            ("2027-01-31T00:00:00Z", 1.0),
            ("2027-02-01T12:00:00Z", 28.0),
            ("2028-02-01T12:00:00Z", 29.0),
        ] {
            assert_eq!(
                daily_budget(500_000.0, 1e9, at(day)),
                500_000.0 / days,
                "{day}"
            );
        }
    }

    /// Spends all it is allowed to, hour by hour, with no `/key` answer after the first.
    #[test]
    fn never_past_the_plan_across_month_and_year_ends() {
        let mut meter = Meter::new(20_000.0);
        let start = at("2026-12-20T00:00:00Z");
        meter.sync(400_000, 100_000, start);
        let mut spent = std::collections::BTreeMap::<i64, f64>::new();
        for hour in 0..24 * 60 {
            let now = start + hour * 3_600;
            while meter.state(now) == MeterState::Open {
                meter.spend(Class::System, 50.0, now);
                *spent.entry(month_end(now)).or_default() += 50.0;
            }
        }
        let months: Vec<f64> = spent.into_values().collect();
        // a budget is checked before a call, so each day may end one call over its share
        assert!((95_000.0..=101_000.0).contains(&months[0]), "{months:?}");
        assert!((495_000.0..=502_000.0).contains(&months[1]), "{months:?}");
        assert!(months[2] > 0.0, "February opened: {months:?}");
    }

    #[test]
    fn a_used_up_month_opens_again_on_the_first() {
        let mut meter = Meter::new(20_000.0);
        let now = at("2026-12-30T12:00:00Z");
        meter.sync(500_000, 0, now);
        let wait = (at("2027-01-01T00:00:00Z") - now) as u64 * 1000;
        assert_eq!(
            meter.state(now),
            MeterState::Exhausted {
                retry_after_ms: wait
            }
        );
        assert_ne!(meter.state(at("2026-12-31T12:00:00Z")), MeterState::Open);
        assert_eq!(meter.state(at("2027-01-01T00:00:01Z")), MeterState::Open);
        assert!((meter.budget() - 500_000.0 / 31.0).abs() < 1e-6);
    }

    #[test]
    fn use_that_drops_during_the_day_is_the_new_month() {
        let mut meter = Meter::new(20_000.0);
        let now = at("2026-12-31T20:00:00Z");
        meter.sync(499_000, 1_000, now);
        meter.sync(5, 499_995, now);
        assert_eq!(meter.spent_today(now), 5.0);
        assert_eq!(meter.state(now), MeterState::Open);
    }

    #[test]
    fn midnight_resets_spend() {
        let mut meter = Meter::new(1_000.0);
        meter.spend(Class::Poll, 1_000.0, NOON);
        let just_after_midnight = NOON + DAY_SECS / 2 + 60;
        assert_eq!(meter.state(just_after_midnight), MeterState::Open);
        assert!(meter.allows(Class::Poll, just_after_midnight));
        meter.spend(Class::Poll, 1.0, just_after_midnight);
        assert_eq!(meter.spent_today(just_after_midnight), 1.0);
    }

    #[test]
    fn ws_messages_cost_a_tenth() {
        let mut meter = Meter::new(1_000.0);
        for _ in 0..25 {
            meter.ws_message(NOON);
        }
        assert!((meter.spent_today(NOON) - 2.5).abs() < 1e-9);
    }

    fn credits_per_min(features: &[&str]) -> f64 {
        features
            .iter()
            .map(|feature| {
                BUDGET
                    .iter()
                    .find(|(name, _)| name == feature)
                    .unwrap_or_else(|| panic!("{feature} missing from BUDGET"))
                    .1
            })
            .sum()
    }

    #[test]
    fn budget_fits() {
        let token_board = credits_per_min(&[
            "Ticker poller",
            "Chart",
            "Tape",
            "Pressure",
            "Launch recorder",
            "Token research",
            "Seed markets",
        ]);
        let discover_board = credits_per_min(&[
            "Ticker poller",
            "Launch recorder",
            "Graduation radar",
            "Launch enrichment",
            "Whale + smart money",
            "Trending",
            "Chart",
        ]);
        assert!(token_board <= 40.0, "token board {token_board}/min");
        assert!(
            discover_board <= 40.0,
            "discover board {discover_board}/min"
        );
        let everything_open: f64 = BUDGET.iter().map(|(_, per_min)| per_min).sum();
        assert!(
            everything_open * 1_440.0 > 20_000.0,
            "shares only matter past the budget"
        );
        assert!(
            SHARES.iter().sum::<f64>() <= 1.0,
            "class shares bound the day's spend"
        );
    }
}
