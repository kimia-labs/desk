use std::collections::VecDeque;

use desk_model::SpotQuote;
use serde_json::{Value, json};

use super::source::{perp_trades, swap_of};
use super::*;
use crate::auto::Prices;
use crate::auto::tests::{Fake as Market, USDC, fee};
use crate::dto::SentOrder;
use crate::spot::WSOL;

const T: &str = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";
const WHALE: &str = "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM";
const HL: &str = "0x00000000000000000000000000000000000000aa";
/// A real clock: the fills are booked with it.
fn t0() -> i64 {
    unix_ms()
}

struct Fake {
    market: Market,
    trades: Mutex<Vec<Seen>>,
    asked_since: Mutex<Vec<i64>>,
    flagged: Mutex<bool>,
    perp: Mutex<PerpNow>,
    perp_orders: Mutex<Vec<OrderRequest>>,
    perp_answers: Mutex<VecDeque<Result<OrderResult>>>,
    /// Coin, long side, level.
    stops: Mutex<Vec<(String, bool, String)>>,
    stop_answers: Mutex<VecDeque<Error>>,
    status: Mutex<Option<OrderResult>>,
    wallet_changed: Mutex<bool>,
}

#[async_trait]
impl World for Fake {
    async fn prices(&self, mints: &[String]) -> Result<Prices> {
        self.market.prices(mints).await
    }
    async fn quote(&self, req: SpotQuoteRequest) -> Result<SpotQuote> {
        self.market.quote(req).await
    }
    async fn held(&self, mint: &str) -> Result<Decimal> {
        self.market.held(mint).await
    }
    async fn swap(&self, quote_id: &str, fee: PriorityFee) -> Result<SentOrder> {
        self.market.swap(quote_id, fee).await
    }
    fn blocked(&self, opens: bool) -> Option<String> {
        self.market.blocked(opens)
    }
    fn tell(&self, text: String) {
        self.market.tell(text);
    }
}

#[async_trait]
impl CopyWorld for Fake {
    async fn recent(
        &self,
        _: CopySource,
        _: &str,
        since: i64,
        known: &HashSet<String>,
    ) -> Result<Vec<Seen>> {
        self.asked_since.lock().unwrap().push(since);
        let all = self.trades.lock().unwrap().clone();
        Ok((all.into_iter().filter(|t| !known.contains(&t.key))).collect())
    }
    async fn token(&self, _: &str) -> Result<(String, bool)> {
        Ok(("BONK".into(), *self.flagged.lock().unwrap()))
    }
    async fn perp(&self, _: &str) -> Result<PerpNow> {
        Ok(*self.perp.lock().unwrap())
    }
    async fn perp_order(&self, req: &OrderRequest) -> Result<OrderResult> {
        self.perp_orders.lock().unwrap().push(req.clone());
        if let Some(r) = self.perp_answers.lock().unwrap().pop_front() {
            return r;
        }
        let Size::Base(size) = req.size else {
            panic!("base sizes only")
        };
        Ok(filled(float(size), 100.0))
    }
    async fn perp_stop(&self, coin: &str, long: bool, at: Decimal) -> Result<()> {
        let at = at.round_dp(4).normalize().to_string();
        (self.stops.lock().unwrap()).push((coin.into(), long, at));
        let refused = self.stop_answers.lock().unwrap().pop_front();
        refused.map_or(Ok(()), Err)
    }
    async fn perp_status(&self, _: &str) -> Result<Option<OrderResult>> {
        Ok(self.status.lock().unwrap().clone())
    }
    fn stay(&self, _: &Path) -> Option<Box<dyn Send>> {
        (!*self.wallet_changed.lock().unwrap()).then(|| Box::new(()) as Box<dyn Send>)
    }
}

fn filled(size: f64, px: f64) -> OrderResult {
    OrderResult {
        client_id: "c".into(),
        venue_order_id: None,
        status: OrderStatus::Filled,
        filled_size: size,
        avg_price: Some(px),
        tx_signature: None,
        message: None,
    }
}

fn config(source: CopySource) -> CopyConfig {
    CopyConfig {
        source,
        address: match source {
            CopySource::Solana => WHALE.into(),
            CopySource::Hyperliquid => HL.into(),
        },
        name: "whale".into(),
        size: CopySize::Fixed(50.0),
        max_trade_usd: 50.0,
        max_day_usd: 120.0,
        max_open_usd: 1_000.0,
        max_drift_pct: 2.0,
        slippage_bps: 50,
        copy_exits: true,
        stop_loss_pct: None,
        blocklist: vec![],
        fee: fee(),
    }
}

struct Rig {
    copier: Copier,
    world: Fake,
    dir: PathBuf,
    now: i64,
    n: usize,
}

impl Rig {
    async fn new(name: &str, config: CopyConfig) -> Self {
        let dir = std::env::temp_dir().join(format!("desk-copy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let market = Market::at(T, 2.0);
        market.set(WSOL, 100.0);
        *market.held.lock().unwrap() = 1_000_000.into();
        let mut r = Self {
            copier: Copier::default(),
            world: Fake {
                market,
                trades: Mutex::default(),
                asked_since: Mutex::default(),
                flagged: Mutex::default(),
                perp: Mutex::new(PerpNow {
                    bid: 99.9,
                    ask: 100.1,
                    lot: 0.01,
                    min_size: 0.01,
                    min_usd: 10.0,
                    held: 0.0,
                }),
                perp_orders: Mutex::default(),
                perp_answers: Mutex::default(),
                stops: Mutex::default(),
                stop_answers: Mutex::default(),
                status: Mutex::default(),
                wallet_changed: Mutex::default(),
            },
            dir,
            now: t0(),
            n: 0,
        };
        r.copier.add(&r.dir, config).unwrap();
        let id = r.id();
        r.copier.set_on(&r.dir, &id, true).unwrap();
        r.tick().await;
        r
    }
    fn id(&self) -> String {
        self.copier.list(&self.dir).follows[0].id.clone()
    }
    async fn tick(&mut self) {
        self.now += 10;
        (self.copier.tick(&self.dir, &self.world, self.now, |_| true)).await;
    }
    /// They trade; Desk looks.
    async fn they(&mut self, did: Did) -> CopyEntry {
        self.n += 1;
        self.now += 10;
        (self.world.trades.lock().unwrap()).push(Seen {
            key: format!("k{}", self.n),
            at_ms: self.now,
            did: Some(did),
        });
        self.tick().await;
        self.last()
    }
    fn last(&self) -> CopyEntry {
        self.copier.list(&self.dir).log[0].clone()
    }
    fn follow(&self) -> CopyFollow {
        self.copier.list(&self.dir).follows[0].clone()
    }
    fn swaps(&self) -> usize {
        self.world.market.swaps()
    }
    fn perps(&self) -> usize {
        self.world.perp_orders.lock().unwrap().len()
    }
}

fn buy(usd: f64) -> Did {
    Did::Swap {
        mint: T.into(),
        is_buy: true,
        amount: usd / 2.0,
        stable: usd,
        sol: 0.0,
        share: 0.0,
    }
}

fn sell(share: f64) -> Did {
    Did::Swap {
        mint: T.into(),
        is_buy: false,
        amount: 100.0,
        stable: 200.0,
        sol: 0.0,
        share,
    }
}

fn perp(opens: bool, long: bool, share: f64) -> Did {
    Did::Perp {
        coin: "SOL".into(),
        long,
        opens,
        size: 10.0,
        px: 100.0,
        share,
        flips: false,
    }
}

#[tokio::test]
async fn a_new_follow_is_off() {
    let r = Rig::new("off", config(CopySource::Solana)).await;
    r.copier.remove(&r.dir, &r.id()).unwrap();
    r.copier.add(&r.dir, config(CopySource::Solana)).unwrap();
    assert!(!r.follow().on);
}

#[tokio::test]
async fn a_trade_is_copied_once_also_after_a_restart() {
    let mut r = Rig::new("once", config(CopySource::Solana)).await;
    let e = r.they(buy(1_000.0)).await;
    assert_eq!((e.status, e.usd), (CopyStatus::Copied, Some(50.0)));
    r.tick().await;
    assert_eq!(r.swaps(), 1);
    // the same trade, though the clock of the new run would let it in
    r.copier = Copier::default();
    r.now -= 60_000;
    r.tick().await;
    r.tick().await;
    assert_eq!(r.swaps(), 1);
    assert_eq!(r.follow().spent_today_usd, 50.0, "still spent");
}

#[tokio::test]
async fn trades_from_while_desk_was_closed_or_the_follow_was_off_are_not_replayed() {
    let mut r = Rig::new("replay", config(CopySource::Solana)).await;
    let missed = Seen {
        key: "missed".into(),
        at_ms: r.now + 5,
        did: Some(buy(100.0)),
    };
    r.copier = Copier::default();
    r.world.trades.lock().unwrap().push(missed);
    r.now += 60_000;
    r.tick().await;
    r.tick().await;
    assert_eq!(r.swaps(), 0);
    let id = r.id();
    r.copier.set_on(&r.dir, &id, false).unwrap();
    r.they_quietly(buy(100.0)).await;
    r.now += 1_000;
    r.copier.set_on(&r.dir, &id, true).unwrap();
    r.tick().await;
    assert_eq!(r.swaps(), 0);
}

impl Rig {
    /// `they` when nothing may be logged for it.
    async fn they_quietly(&mut self, did: Did) {
        self.n += 1;
        self.now += 10;
        (self.world.trades.lock().unwrap()).push(Seen {
            key: format!("k{}", self.n),
            at_ms: self.now,
            did: Some(did),
        });
        self.tick().await;
    }
}

#[tokio::test]
async fn a_trade_seen_late_is_skipped_with_the_reason() {
    let mut r = Rig::new("late", config(CopySource::Solana)).await;
    r.world.trades.lock().unwrap().push(Seen {
        key: "late".into(),
        at_ms: r.now + 1,
        did: Some(buy(100.0)),
    });
    r.now += LATE_MS + 5_000;
    r.tick().await;
    assert_eq!((r.swaps(), r.last().status), (0, CopyStatus::Skipped));
    assert!(r.last().note.unwrap().contains("late"));
}

#[tokio::test]
async fn the_caps_hold_per_trade_per_day_and_open_and_survive_a_restart() {
    let mut c = config(CopySource::Solana);
    c.size = CopySize::Percent(10.0);
    let mut r = Rig::new("caps", c.clone()).await;
    assert_eq!(r.they(buy(200.0)).await.usd, Some(20.0), "10% of theirs");
    assert_eq!(r.they(buy(1e6)).await.usd, Some(50.0), "per trade");
    r.copier = Copier::default();
    r.tick().await;
    assert_eq!(r.they(buy(1e6)).await.usd, Some(50.0));
    // 120 a day is reached
    let e = r.they(buy(1e6)).await;
    assert_eq!((e.status, r.swaps()), (CopyStatus::Skipped, 3));
    assert!(e.note.unwrap().contains("$120 a day"));

    c.max_day_usd = 1e6;
    c.max_open_usd = 130.0;
    r.copier.update(&r.dir, &r.id(), c).unwrap();
    let e = r.they(buy(1e6)).await;
    assert!(e.note.unwrap().contains("$130 open"));
    // sold by hand: there is room again
    *r.world.market.held.lock().unwrap() = 1.into();
    assert_eq!(r.they(buy(1e6)).await.status, CopyStatus::Copied);
}

#[tokio::test]
async fn what_it_spends_is_on_disk_before_the_swap_goes_out() {
    let mut r = Rig::new("before", config(CopySource::Solana)).await;
    let (file, seen) = (r.dir.join(FILE), Arc::new(Mutex::new(vec![])));
    let s = seen.clone();
    *r.world.market.on_swap.lock().unwrap() = Some(Box::new(move || {
        let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        s.lock().unwrap().push(v);
    }));
    r.they(buy(100.0)).await;
    let v = &seen.lock().unwrap()[0];
    assert_eq!(v["follows"][0]["spentUsd"], 50.0);
    assert_eq!(v["follows"][0]["seen"][0][0], "k1");
    assert_eq!(v["log"][0]["status"], "sending");
}

#[tokio::test]
async fn nothing_is_sent_when_it_cant_be_saved() {
    let mut r = Rig::new("nosave", config(CopySource::Solana)).await;
    std::fs::remove_dir_all(&r.dir).unwrap();
    r.world.trades.lock().unwrap().push(Seen {
        key: "k".into(),
        at_ms: r.now + 5,
        did: Some(buy(100.0)),
    });
    r.tick().await;
    assert_eq!(r.swaps(), 0);
}

#[tokio::test]
async fn an_unknown_outcome_counts_as_spent_until_the_chain_says_otherwise() {
    let mut r = Rig::new("unknown", config(CopySource::Solana)).await;
    (r.world.market.answers.lock().unwrap()).push(Error::Unknown("no answer".into()));
    let e = r.they(buy(100.0)).await;
    assert_eq!(e.status, CopyStatus::Unknown);
    let f = r.follow();
    assert_eq!((f.spent_today_usd, f.open_usd), (50.0, 50.0));
    r.copier = Copier::default();
    r.tick().await;
    assert_eq!((r.swaps(), r.last().status), (1, CopyStatus::Unknown));
    let id = e.order_id.unwrap();
    r.copier.resolved(&r.dir, &id, SwapOutcome::Dropped, None);
    let f = r.follow();
    assert_eq!((f.spent_today_usd, f.open_usd), (0.0, 0.0));
    assert_eq!(r.last().status, CopyStatus::Failed);
}

#[tokio::test]
async fn a_failed_copy_gives_the_money_back_and_is_not_tried_again() {
    let mut r = Rig::new("failed", config(CopySource::Solana)).await;
    r.world
        .market
        .answers
        .lock()
        .unwrap()
        .push(reject("no route"));
    let e = r.they(buy(100.0)).await;
    assert_eq!(
        (e.status, e.note),
        (CopyStatus::Failed, Some("no route".into()))
    );
    r.tick().await;
    assert_eq!((r.swaps(), r.follow().spent_today_usd), (1, 0.0));
}

#[tokio::test]
async fn bad_tokens_and_prices_are_skipped() {
    let mut r = Rig::new("bad", config(CopySource::Solana)).await;
    let mut why = vec![];
    // 5% above theirs
    r.world.market.set(T, 2.1);
    why.push(r.they(buy(100.0)).await.note.unwrap());
    r.world
        .market
        .px
        .lock()
        .unwrap()
        .get_mut(T)
        .unwrap()
        .liquidity = 100.0;
    why.push(r.they(buy(100.0)).await.note.unwrap());
    r.world.market.set(T, 2.0);
    *r.world.flagged.lock().unwrap() = true;
    why.push(r.they(buy(100.0)).await.note.unwrap());
    *r.world.flagged.lock().unwrap() = false;
    *r.world.market.blocked.lock().unwrap() = Some("Desk is locked".into());
    why.push(r.they(buy(100.0)).await.note.unwrap());
    *r.world.market.blocked.lock().unwrap() = None;
    let mut c = config(CopySource::Solana);
    c.blocklist = vec!["bonk ".into()];
    r.copier.update(&r.dir, &r.id(), c).unwrap();
    why.push(r.they(buy(100.0)).await.note.unwrap());
    why.push(
        r.they(Did::Other("one for another".into()))
            .await
            .note
            .unwrap(),
    );
    for (why, part) in why.iter().zip([
        "+5.0% from theirs",
        "pools hold only",
        "suspicious",
        "Desk is locked",
        "blocklist",
        "one for another",
    ]) {
        assert!(why.contains(part), "{why} / {part}");
    }
    assert_eq!(r.swaps(), 0);
}

#[tokio::test]
async fn sells_take_their_share_of_what_was_copied_and_nothing_else() {
    let mut r = Rig::new("sells", config(CopySource::Solana)).await;
    // the wallet holds a million of it from elsewhere
    let e = r.they(sell(1.0)).await;
    assert_eq!((e.status, r.swaps()), (CopyStatus::Skipped, 0));
    r.they(buy(100.0)).await;
    r.they(sell(0.5)).await;
    r.they(sell(1.0)).await;
    let sold: Vec<f64> = (r.world.market.swapped.lock().unwrap()[1..].iter())
        .map(|q| q.in_amount)
        .collect();
    assert_eq!(sold, [12.5, 12.5]);
    assert_eq!(r.follow().open_usd, 0.0);
    assert_eq!(
        r.follow().spent_today_usd,
        50.0,
        "a sell doesn't refill the day"
    );
}

#[tokio::test]
async fn an_exit_that_isnt_copied_is_told() {
    let mut c = config(CopySource::Solana);
    c.copy_exits = false;
    let mut r = Rig::new("told", c).await;
    r.they(buy(100.0)).await;
    r.they(sell(1.0)).await;
    assert_eq!(r.swaps(), 1);
    let told = r.world.market.told.lock().unwrap();
    assert!(
        told.last().unwrap().contains("You still hold it"),
        "{told:?}"
    );
}

#[tokio::test]
async fn panic_and_a_wallet_change_stop_it() {
    let mut r = Rig::new("panic", config(CopySource::Solana)).await;
    *r.world.wallet_changed.lock().unwrap() = true;
    r.they_quietly(buy(100.0)).await;
    assert_eq!(r.swaps(), 0);
    *r.world.wallet_changed.lock().unwrap() = false;
    assert!(r.copier.stop_all(&r.dir).is_empty());
    r.they_quietly(buy(100.0)).await;
    assert_eq!((r.swaps(), r.copier.running(&r.dir)), (0, 0));
    r.copier = Copier::default();
    assert_eq!(r.copier.running(&r.dir), 0, "off after a restart too");
    let other = r.dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(r.copier.list(&other).follows.is_empty());
}

#[tokio::test]
async fn perps_open_within_the_caps_and_close_reduce_only() {
    let mut r = Rig::new("perps", config(CopySource::Hyperliquid)).await;
    let e = r.they(perp(true, true, 0.0)).await;
    assert_eq!(e.status, CopyStatus::Copied);
    r.world.perp.lock().unwrap().held = 5.0;
    r.they(perp(false, true, 0.5)).await;
    r.they(perp(false, true, 1.0)).await;
    let all = r.world.perp_orders.lock().unwrap().clone();
    let sizes: Vec<String> = (all.iter())
        .map(|o| match &o.size {
            Size::Base(s) => s.normalize().to_string(),
            Size::Usd(_) => panic!("base sizes only"),
        })
        .collect();
    // 50 / 100.6: never over the cap at the worst fill
    assert_eq!(sizes, ["0.49", "0.24", "0.25"]);
    assert_eq!(
        all.iter().map(|o| o.reduce_only).collect::<Vec<_>>(),
        [false, true, true]
    );
    assert_eq!(all[1].side, OrderSide::Sell);
    assert_eq!(r.follow().open_usd, 0.0);
}

#[tokio::test]
async fn perps_against_your_own_position_too_small_or_moved_are_skipped() {
    let mut r = Rig::new("perp-skip", config(CopySource::Hyperliquid)).await;
    r.world.perp.lock().unwrap().held = -1.0;
    assert!(
        r.they(perp(true, true, 0.0))
            .await
            .note
            .unwrap()
            .contains("other side")
    );
    r.world.perp.lock().unwrap().held = 0.0;
    r.world.perp.lock().unwrap().ask = 103.0;
    assert!(
        r.they(perp(true, true, 0.0))
            .await
            .note
            .unwrap()
            .contains("from theirs")
    );
    r.world.perp.lock().unwrap().ask = 100.1;
    r.world.perp.lock().unwrap().min_usd = 51.0;
    assert!(
        r.they(perp(true, true, 0.0))
            .await
            .note
            .unwrap()
            .contains("smallest")
    );
    assert_eq!(r.perps(), 0);
}

fn with_stop() -> CopyConfig {
    CopyConfig {
        stop_loss_pct: Some(5.0),
        ..config(CopySource::Hyperliquid)
    }
}

#[tokio::test]
async fn copied_perps_bring_a_stop_and_keep_one_for_the_whole_position() {
    let mut c = with_stop();
    c.max_day_usd = 500.0;
    let mut r = Rig::new("stop", c).await;
    r.they(perp(true, true, 0.0)).await;
    r.world.perp.lock().unwrap().held = 0.49;
    // bought higher: the one stop moves to 5% under the average
    (r.world.perp_answers.lock().unwrap()).push_back(Ok(filled(0.49, 102.0)));
    let e = r.they(perp(true, true, 0.0)).await;
    assert_eq!((e.status, e.note), (CopyStatus::Copied, None));
    // closes send no stop: the venue shrinks and drops the position's own
    r.world.perp.lock().unwrap().held = 0.98;
    r.they(perp(false, true, 0.5)).await;
    r.world.perp.lock().unwrap().held = 0.49;
    r.they(perp(false, true, 1.0)).await;
    let sent: Vec<_> = (r.world.perp_orders.lock().unwrap().iter())
        .map(|o| (o.stop_loss.clone()).map(|s| s.trigger_price.normalize().to_string()))
        .collect();
    let own = Some("95.095".to_owned());
    assert_eq!(sent, [own.clone(), own, None, None]);
    let stop = |at: &str| ("SOL".to_owned(), true, at.to_owned());
    assert_eq!(*r.world.stops.lock().unwrap(), [stop("95"), stop("95.95")]);

    r.world.perp.lock().unwrap().held = 0.0;
    r.they(perp(true, false, 0.0)).await;
    let last = r.world.perp_orders.lock().unwrap().last().cloned().unwrap();
    let at = last.stop_loss.unwrap().trigger_price;
    assert_eq!(at.normalize().to_string(), "104.895", "above a short");
    assert!(!r.world.stops.lock().unwrap().last().unwrap().1);
}

#[tokio::test]
async fn a_refused_stop_is_told_and_noted() {
    let mut r = Rig::new("stop-refused", with_stop()).await;
    (r.world.stop_answers.lock().unwrap()).push_back(reject("Bad trigger"));
    let e = r.they(perp(true, true, 0.0)).await;
    assert!(e.note.unwrap().contains("only the one sent with"));
    // neither went in
    r.world.perp.lock().unwrap().held = 0.49;
    (r.world.stop_answers.lock().unwrap()).push_back(reject("Bad trigger"));
    (r.world.perp_answers.lock().unwrap()).push_back(Ok(OrderResult {
        message: Some("The position has NO stop-loss".into()),
        ..filled(0.4, 100.0)
    }));
    let e = r.they(perp(true, true, 0.0)).await;
    assert_eq!(e.status, CopyStatus::Copied);
    assert!(e.note.unwrap().contains("NO stop-loss"));
    let told = r.world.market.told.lock().unwrap().join("|");
    assert!(told.contains("Bad trigger") && told.contains("NO stop-loss"));
}

#[tokio::test]
async fn a_position_that_is_partly_yours_gets_no_stop_from_a_copy() {
    let mut r = Rig::new("stop-mixed", with_stop()).await;
    r.world.perp.lock().unwrap().held = 1.0;
    let e = r.they(perp(true, true, 0.0)).await;
    assert!(e.note.unwrap().contains("wasn't copied"));
    assert_eq!((r.perps(), r.world.stops.lock().unwrap().len()), (0, 0));
}

#[tokio::test]
async fn a_copy_confirmed_after_a_restart_gets_its_stop_once() {
    let mut r = Rig::new("stop-late", with_stop()).await;
    (r.world.perp_answers.lock().unwrap()).push_back(Err(Error::Unknown("lost".into())));
    r.they(perp(true, true, 0.0)).await;
    assert!(r.world.stops.lock().unwrap().is_empty());
    r.copier = Copier::default();
    r.world.perp.lock().unwrap().held = 0.3;
    *r.world.status.lock().unwrap() = Some(filled(0.3, 100.0));
    r.tick().await;
    r.tick().await;
    assert_eq!((r.perps(), r.world.stops.lock().unwrap().len()), (1, 1));
}

/// A follow saved before the setting existed goes on without a stop-loss.
#[tokio::test]
async fn an_old_follow_loads_and_trades_as_before() {
    let mut r = Rig::new("stop-old", config(CopySource::Hyperliquid)).await;
    let file = r.dir.join(FILE);
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let config = v["follows"][0]["config"].as_object_mut().unwrap();
    config.remove("stopLossPct").unwrap();
    std::fs::write(&file, v.to_string()).unwrap();
    r.copier = Copier::default();
    r.tick().await;
    assert!(r.follow().on);
    r.they(perp(true, true, 0.0)).await;
    assert_eq!(r.world.perp_orders.lock().unwrap()[0].stop_loss, None);
    assert!(r.world.stops.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_unknown_perp_order_is_looked_up_not_sent_again() {
    let mut r = Rig::new("perp-unknown", config(CopySource::Hyperliquid)).await;
    (r.world.perp_answers.lock().unwrap()).push_back(Err(Error::Unknown("lost".into())));
    *r.world.status.lock().unwrap() = Some(OrderResult {
        status: OrderStatus::Open,
        ..filled(0.0, 0.0)
    });
    assert_eq!(
        r.they(perp(true, true, 0.0)).await.status,
        CopyStatus::Unknown
    );
    *r.world.status.lock().unwrap() = Some(filled(0.3, 100.0));
    r.tick().await;
    assert_eq!((r.perps(), r.last().status), (1, CopyStatus::Copied));
    let f = r.follow();
    assert!((f.spent_today_usd - 30.0).abs() < 1e-9 && (f.open_usd - 30.0).abs() < 1e-9);
}

#[test]
fn bad_limits_are_refused() {
    let ok = config(CopySource::Solana);
    ok.check().unwrap();
    let bad: [fn(&mut CopyConfig); 10] = [
        |c| c.address = "0x12".into(),
        |c| c.size = CopySize::Fixed(f64::NAN),
        |c| c.size = CopySize::Percent(101.0),
        |c| c.max_trade_usd = 0.0,
        |c| c.max_day_usd = f64::INFINITY,
        |c| c.max_trade_usd = 121.0,
        |c| c.max_drift_pct = 21.0,
        |c| c.slippage_bps = 501,
        |c| c.source = CopySource::Hyperliquid,
        |c| c.stop_loss_pct = Some(5.0),
    ];
    for (i, f) in bad.iter().enumerate() {
        let mut c = ok.clone();
        f(&mut c);
        assert!(c.check().is_err(), "{i}");
    }
    let mut c = with_stop();
    c.check().unwrap();
    for pct in [0.0, 50.1, f64::NAN] {
        c.stop_loss_pct = Some(pct);
        assert!(c.check().is_err(), "{pct}");
    }
}

/// A transaction of `WHALE`: lamports of [whale, token account], token rows (mint, before, after).
fn tx(lamports: [(i64, i64); 2], tokens: &[(&str, &str, &str)], signers: u64) -> Value {
    let rows = |after: bool| -> Vec<Value> {
        (tokens.iter())
            .map(|(m, b, a)| {
                json!({"accountIndex": 1, "mint": m, "owner": WHALE,
                    "uiTokenAmount": {"uiAmountString": if after { a } else { b }}})
            })
            .collect()
    };
    json!({
        "meta": {"err": null, "fee": 5000,
            "preBalances": [lamports[0].0, lamports[1].0],
            "postBalances": [lamports[0].1, lamports[1].1],
            "preTokenBalances": rows(false), "postTokenBalances": rows(true)},
        "transaction": {"message": {"accountKeys": [WHALE, "acc"],
            "header": {"numRequiredSignatures": signers}}},
    })
}

#[test]
fn swaps_are_read_from_what_the_wallet_gained_and_gave() {
    // 1 SOL for 500 tokens; rent of the new account is no price
    let rent = 2_039_280;
    let t = tx(
        [(5_000_000_000, 4_000_000_000 - 5000 - rent), (0, rent)],
        &[(T, "0", "500")],
        1,
    );
    let want = Did::Swap {
        mint: T.into(),
        is_buy: true,
        amount: 500.0,
        stable: 0.0,
        sol: 1.0,
        share: 0.0,
    };
    assert_eq!(swap_of(&t, WHALE), Some(want));
    // a quarter sold for USDC
    let t = tx(
        [(1_000_000, 995_000), (0, 0)],
        &[(T, "400", "300"), (USDC, "1", "201")],
        1,
    );
    let want = Did::Swap {
        mint: T.into(),
        is_buy: false,
        amount: 100.0,
        stable: 200.0,
        sol: 0.0,
        share: 0.25,
    };
    assert_eq!(swap_of(&t, WHALE), Some(want));
    let two = [(T, "4", "0"), ("other", "0", "9")];
    let t = tx([(1_000_000, 995_000), (0, 0)], &two, 1);
    assert!(matches!(swap_of(&t, WHALE), Some(Did::Other(_))));
}

#[test]
fn transfers_gifts_and_failures_are_no_trades() {
    let same = [(1_000_000, 995_000), (0, 0)];
    let gift = tx(same, &[(T, "0", "500")], 1);
    assert_eq!(swap_of(&gift, WHALE), None, "nothing was paid");
    let sent = tx(same, &[(T, "500", "0")], 1);
    assert_eq!(swap_of(&sent, WHALE), None);
    let both = tx(same, &[(T, "0", "500"), (USDC, "0", "5")], 1);
    assert_eq!(swap_of(&both, WHALE), None, "gained on both sides");
    let bait = tx(same, &[(T, "0", "500"), (USDC, "5", "0")], 0);
    assert_eq!(swap_of(&bait, WHALE), None, "not signed by them");
    let mut failed = tx(same, &[(T, "0", "500"), (USDC, "5", "0")], 1);
    failed["meta"]["err"] = json!({"InstructionError": [0, "x"]});
    assert_eq!(swap_of(&failed, WHALE), None);
}

#[test]
fn hyperliquid_fills_become_trades() {
    let fill = |coin: &str, side: &str, dir: &str, sz: &str, start: &str, oid: u64| {
        json!({"coin": coin, "px": "100", "sz": sz, "side": side, "time": 5, "dir": dir,
            "startPosition": start, "oid": oid})
    };
    let all = perp_trades(&json!([
        fill("SOL", "B", "Open Long", "1", "0", 1),
        fill("SOL", "B", "Open Long", "2", "1", 1),
        fill("SOL", "B", "Close Short", "1", "-4", 2),
        fill("SOL", "A", "Long > Short", "6", "2", 3),
        fill("@107", "B", "Buy", "1", "0", 4),
    ]))
    .unwrap();
    let did = |i: usize| all[i].did.clone().unwrap();
    let p = |long, opens, size, share, flips| Did::Perp {
        coin: "SOL".into(),
        long,
        opens,
        size,
        px: 100.0,
        share,
        flips,
    };
    assert_eq!(all.len(), 4, "part fills are one trade");
    let Did::Perp {
        size, opens, long, ..
    } = did(0)
    else {
        panic!()
    };
    assert_eq!((size, opens, long), (3.0, true, true));
    assert_eq!(did(1), p(false, false, 1.0, 0.25, false));
    assert_eq!(did(2), p(true, false, 6.0, 1.0, true));
    assert!(matches!(did(3), Did::Other(_)));
    assert!(perp_trades(&json!({"error": "x"})).is_err());
}

/// Public data only: the parsers against what the network really answers.
#[tokio::test]
#[ignore = "live: public Solana RPC and Hyperliquid"]
async fn live_reads_public_trades() {
    let rpc = desk_phoenix::tx::Rpc::new("https://api.mainnet-beta.solana.com");
    let jupiter = "JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4";
    let params = json!([jupiter, {"limit": 30, "commitment": "confirmed"}]);
    let sigs = (rpc.call("getSignaturesForAddress", params).await).unwrap();
    let mut found = 0;
    for s in sigs
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["err"].is_null())
    {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let sig = s["signature"].as_str().unwrap();
        let Ok(tx) = rpc.transaction(sig).await else {
            continue;
        };
        let Some(owner) = tx["transaction"]["message"]["accountKeys"][0].as_str() else {
            continue;
        };
        let did = swap_of(&tx, owner);
        println!("{sig} {did:?}");
        found += usize::from(matches!(did, Some(Did::Swap { .. })));
    }
    assert!(found > 0);
    let body = json!({"type": "userFills", "user": "0xdfc24b077bc1425ad1dea75bcb6f8158e10df303"});
    let r = reqwest::Client::new()
        .post("https://api.hyperliquid.xyz/info")
        .json(&body);
    let fills = r.send().await.unwrap().json().await.unwrap();
    let all = perp_trades(&fills).unwrap();
    println!("{} trades, first {:?}", all.len(), all.first());
}
