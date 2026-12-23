//! Everything Desk sends to a venue about an order, and what came of it: one JSON line when it
//! leaves, one with the answer. Append-only, so a crash loses at most the line being written.
//! Lines are written by a thread of their own: a slow or full disk can't hold up an order.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Decimal, Error, Event, Fill, FillHistory, FundingPayment, FundingRate,
    MarginMode, Market, OnBook, OrderKind, OrderRequest, OrderResult, OrderSide, OrderStatus,
    PredictionEvent, Pubkey, Result, SentStop, Side, Signer, Size, StopCheck, Subscription, Ticker,
    TimeInForce, TpSl, Transfer, TwapRequest, Venue, VenueAccount, VenueId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{oneshot, watch};
use ts_rs::TS;

use crate::app::unix_ms;
use crate::dto::SentOrder;
use crate::timing::TimedSigner;

const FILE: &str = "orders.jsonl";
/// A file is closed at this size and the oldest one dropped: about 100 000 orders in all.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const OLD_FILES: u32 = 4;
const ALL: &str = "all open orders";
const MAX_TEXT: usize = 400;
const READ_TIMEOUT: Duration = Duration::from_secs(20);

/// Where in Desk an order came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OrderFrom {
    /// Not said.
    #[default]
    Desk,
    Ticket,
    QuickBuy,
    Hotkey,
    Chart,
    Ladder,
    Positions,
    Orders,
    Panic,
    Cli,
    Algo,
    Pair,
    Strategy,
    LossLimit,
    /// The watch that puts a missing stop on filled orders.
    StopGuard,
    Copy,
    /// A waiting spot order whose price came.
    SpotOrder,
    Telegram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OrderAction {
    Place,
    Swap,
    Cancel,
    Move,
    CancelAll,
    SetStops,
    /// A second look at an order whose answer never came.
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OrderOutcomeKind {
    /// No answer written: still on its way, or Desk closed before it came.
    Sent,
    Accepted,
    /// Refused by the venue or by Desk, nothing happened there.
    Refused,
    /// It may have gone through.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OrderLogEntry {
    pub id: String,
    /// Unix ms when it left.
    pub at: i64,
    pub from: OrderFrom,
    pub wallet: Option<String>,
    pub venue: VenueId,
    pub action: OrderAction,
    pub symbol: Option<String>,
    /// "buy 2 at 140, post only".
    pub what: String,
    pub client_id: Option<String>,
    /// The stop-loss an order was sent with, to find it missing after a restart. Lines of older
    /// versions have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    pub stop_loss: Option<TpSl>,
    pub outcome: OrderOutcomeKind,
    /// What the venue said, or why it was refused.
    pub answer: Option<String>,
    pub venue_order_id: Option<String>,
    pub tx_signature: Option<String>,
    /// Without the time Touch ID waited, when it got that far.
    pub latency_ms: Option<u32>,
}

tokio::task_local! {
    static FROM: OrderFrom;
}

/// Orders sent inside `f` are logged as coming from there.
pub async fn sent_from<T>(from: Option<OrderFrom>, f: impl Future<Output = T>) -> T {
    match from {
        Some(from) => FROM.scope(from, f).await,
        None => f.await,
    }
}

fn from_here() -> OrderFrom {
    FROM.try_with(|f| *f).unwrap_or_default()
}

/// Error texts come from outside. Addresses can hold an API key and long tokens can be
/// signatures, so neither is kept.
pub(crate) fn clean(text: &str) -> String {
    let words = text.split_whitespace().map(|w| match w.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let host = host.rsplit('@').next().unwrap_or_default();
            format!("{scheme}://{host}/…")
        }
        None => {
            let run = w.split(|c: char| !c.is_ascii_alphanumeric() && !"+/=_-".contains(c));
            let is_secret = |s: &str| s.len() >= 64 || s.to_lowercase().starts_with("api-key=");
            match run.into_iter().any(is_secret) {
                true => "[hidden]".to_owned(),
                false => w.to_owned(),
            }
        }
    });
    let text = words.collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

// ---------- the file ----------

struct Files {
    path: PathBuf,
    /// Open for appending, with its size. None: not opened yet or the last write failed.
    open: Option<(std::fs::File, u64)>,
}

impl Files {
    /// 0 is the one being written, then the older ones.
    fn nth(&self, n: u32) -> PathBuf {
        match n {
            0 => self.path.clone(),
            n => self.path.with_extension(format!("{n}.jsonl")),
        }
    }

    fn open(&self) -> std::io::Result<(std::fs::File, u64)> {
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).read(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&self.path)?;
        let mut size = f.metadata()?.len();
        if size > 0 {
            // a crash can leave half a line: the next one must not be glued to it
            let mut last = [0];
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
            if last != *b"\n" {
                f.write_all(b"\n")?;
                size += 1;
            }
        }
        Ok((f, size))
    }

    fn append(&mut self, line: &str) -> std::io::Result<()> {
        let (mut f, mut size) = match self.open.take() {
            Some(open) => open,
            None => self.open()?,
        };
        if size + line.len() as u64 > MAX_FILE_BYTES {
            drop(f);
            for n in (0..OLD_FILES).rev() {
                match std::fs::rename(self.nth(n), self.nth(n + 1)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            (f, size) = self.open()?;
        }
        f.write_all(line.as_bytes())?;
        self.open = Some((f, size + line.len() as u64));
        Ok(())
    }

    /// Newest first; the last line of an order wins, unreadable ones are skipped.
    fn read(&self) -> Vec<OrderLogEntry> {
        let mut all: Vec<OrderLogEntry> = vec![];
        let mut at: HashMap<String, usize> = HashMap::new();
        for n in (0..=OLD_FILES).rev() {
            let raw = std::fs::read(self.nth(n)).unwrap_or_default();
            for line in raw.split(|b| *b == b'\n') {
                let Ok(e) = serde_json::from_slice::<OrderLogEntry>(line) else {
                    continue;
                };
                match at.get(&e.id) {
                    Some(i) => all[*i] = e,
                    None => {
                        at.insert(e.id.clone(), all.len());
                        all.push(e);
                    }
                }
            }
        }
        all.reverse();
        all.sort_by_key(|e| std::cmp::Reverse(e.at));
        all
    }
}

enum Job {
    Write(Box<OrderLogEntry>),
    Read(oneshot::Sender<Vec<OrderLogEntry>>),
}

pub struct OrderLog {
    jobs: mpsc::Sender<Job>,
    count: AtomicU64,
    /// Client ids `found` has logged.
    checked: Mutex<HashSet<String>>,
}

impl OrderLog {
    pub fn new(dir: &Path) -> Arc<Self> {
        let (jobs, todo) = mpsc::channel();
        let mut files = Files {
            path: dir.join(FILE),
            open: None,
        };
        let run = move || {
            for job in todo {
                match job {
                    Job::Write(entry) => {
                        let line = serde_json::to_string(&entry).map_err(std::io::Error::other);
                        if let Err(e) = line.and_then(|l| files.append(&(l + "\n"))) {
                            tracing::warn!(error = %e, "order log not written");
                        }
                    }
                    Job::Read(to) => drop(to.send(files.read())),
                }
            }
        };
        let thread = std::thread::Builder::new().name("order-log".into());
        if let Err(e) = thread.spawn(run) {
            tracing::warn!(error = %e, "order log is off");
        }
        Arc::new(Self {
            jobs,
            count: AtomicU64::new(0),
            checked: Mutex::default(),
        })
    }

    /// `None`: it couldn't be read.
    pub async fn read(&self) -> Option<Vec<OrderLogEntry>> {
        let (to, answer) = oneshot::channel();
        self.jobs.send(Job::Read(to)).ok()?;
        (tokio::time::timeout(READ_TIMEOUT, answer).await.ok()?).ok()
    }

    fn write(&self, entry: &OrderLogEntry) {
        // the thread is gone only when it could not start
        let _ = self.jobs.send(Job::Write(Box::new(entry.clone())));
    }

    /// Logs that `action` is on its way. Close it with the answer.
    pub fn start(
        self: &Arc<Self>,
        wallet: Option<String>,
        venue: VenueId,
        action: OrderAction,
        symbol: Option<&str>,
        what: String,
    ) -> Started {
        let s = self.draft(wallet, venue, action, symbol, what);
        self.write(&s.entry);
        s
    }

    /// `start` for something that is only worth a line once it is over.
    pub fn draft(
        self: &Arc<Self>,
        wallet: Option<String>,
        venue: VenueId,
        action: OrderAction,
        symbol: Option<&str>,
        what: String,
    ) -> Started {
        let at = unix_ms();
        let n = self.count.fetch_add(1, Ordering::Relaxed);
        let entry = OrderLogEntry {
            id: format!("{at}-{n}"),
            at,
            from: from_here(),
            wallet,
            venue,
            action,
            symbol: symbol.map(str::to_owned),
            what,
            client_id: None,
            stop_loss: None,
            outcome: OrderOutcomeKind::Sent,
            answer: None,
            venue_order_id: None,
            tx_signature: None,
            latency_ms: None,
        };
        Started {
            log: self.clone(),
            entry,
            took: AtomicU32::new(u32::MAX),
        }
    }

    pub fn start_order(
        self: &Arc<Self>,
        wallet: Option<String>,
        venue: VenueId,
        req: &OrderRequest,
    ) -> Started {
        let what = describe(req);
        let mut s = self.draft(wallet, venue, OrderAction::Place, Some(&req.symbol), what);
        s.entry.client_id = Some(req.client_id.clone());
        s.entry.stop_loss = req.stop_loss.clone();
        self.write(&s.entry);
        s
    }

    /// What a lost answer turned out to be, once per run of the app.
    pub fn found(
        self: &Arc<Self>,
        wallet: Option<String>,
        venue: VenueId,
        client_id: &str,
        found: Option<&OrderResult>,
    ) {
        let mut seen = self.checked.lock().unwrap_or_else(|e| e.into_inner());
        if !seen.insert(client_id.to_owned()) {
            return;
        }
        let what = "looked up after its answer was lost".to_owned();
        let mut s = self.draft(wallet, venue, OrderAction::Check, None, what);
        s.entry.client_id = Some(client_id.to_owned());
        match found {
            Some(r) => s.order(&Ok(r.clone())),
            None => s.close(
                OrderOutcomeKind::Refused,
                Some("it never went through".into()),
            ),
        }
    }

    /// A command Desk turned down before it ran (the wallet changed, or is changing).
    pub fn turned_down(
        self: &Arc<Self>,
        wallet: Option<&str>,
        name: &str,
        args: &Value,
        e: &Error,
    ) {
        let get = |key: &str| args[key].as_str();
        let wallet = wallet.map(str::to_owned);
        let read = |v: &Value| serde_json::from_value::<OrderRequest>(v.clone()).ok();
        let venue = serde_json::from_value(args["venue"].clone()).unwrap_or(VenueId::Solana);
        let reqs: Vec<_> = match name {
            "place_order" => read(&args["req"]).into_iter().collect(),
            "place_orders" => (args["reqs"].as_array().into_iter().flatten())
                .filter_map(read)
                .collect(),
            _ => vec![],
        };
        for req in &reqs {
            self.start_order(wallet.clone(), venue, req).refused(e);
        }
        let (action, what) = match name {
            "cancel_order" => {
                let id = get("venueOrderId").unwrap_or_default();
                (OrderAction::Cancel, format!("order {id}"))
            }
            "move_order" => {
                let id = get("venueOrderId").unwrap_or_default();
                (OrderAction::Move, format!("order {id}"))
            }
            "cancel_all" => (OrderAction::CancelAll, ALL.to_owned()),
            "set_position_tpsl" => (OrderAction::SetStops, "stops".to_owned()),
            "spot_swap" => (OrderAction::Swap, "swap".to_owned()),
            _ => return,
        };
        self.draft(wallet, venue, action, get("symbol"), what)
            .refused(e);
    }
}

pub struct Started {
    log: Arc<OrderLog>,
    entry: OrderLogEntry,
    took: AtomicU32,
}

impl Started {
    /// Its client id, when `start` was called without an order.
    pub fn named(&mut self, client_id: &str) {
        self.entry.client_id = Some(client_id.to_owned());
    }

    pub fn took(&self, timed: &TimedSigner<'_>) {
        self.took.store(timed.latency_ms(), Ordering::Relaxed);
    }

    fn close(mut self, outcome: OrderOutcomeKind, answer: Option<String>) {
        self.entry.outcome = outcome;
        self.entry.answer = answer.map(|a| clean(&a));
        let took = self.took.load(Ordering::Relaxed);
        self.entry.latency_ms = (took != u32::MAX).then_some(took);
        self.log.write(&self.entry);
    }

    pub fn refused(self, e: &Error) {
        let kind = match e {
            Error::Unknown(_) => OrderOutcomeKind::Unknown,
            _ => OrderOutcomeKind::Refused,
        };
        self.close(kind, Some(e.to_string()));
    }

    pub fn order(mut self, r: &Result<OrderResult>) {
        let r = match r {
            Ok(r) => r,
            Err(e) => return self.refused(e),
        };
        self.entry.client_id = Some(r.client_id.clone());
        self.entry.venue_order_id = r.venue_order_id.clone();
        self.entry.tx_signature = r.tx_signature.clone();
        let outcome = match r.status {
            OrderStatus::Rejected => OrderOutcomeKind::Refused,
            _ => OrderOutcomeKind::Accepted,
        };
        let status = serde_json::to_value(r.status).ok();
        let mut said = status
            .as_ref()
            .and_then(|s| s.as_str())
            .unwrap_or_default()
            .to_owned();
        if r.filled_size > 0.0 {
            said += &format!(", {} filled", r.filled_size);
            said += &r.avg_price.map_or(String::new(), |p| format!(" at {p}"));
        }
        if let Some(m) = &r.message {
            said += &format!(": {m}");
        }
        self.close(outcome, Some(said));
    }

    /// `order`, with the latency it was sent back with.
    pub fn sent(self, r: &Result<SentOrder>) {
        if let Ok(SentOrder {
            latency_ms: Some(ms),
            ..
        }) = r
        {
            self.took.store(*ms, Ordering::Relaxed);
        }
        match r {
            Ok(s) => self.order(&Ok(s.result.clone())),
            Err(e) => self.refused(e),
        }
    }

    /// The stop watch had a go. No line while it only waits: it looks every second.
    pub fn guarded(mut self, is_done: bool, told: &[String]) {
        self.entry.from = OrderFrom::StopGuard;
        match (is_done, told) {
            (true, _) => self.close(OrderOutcomeKind::Accepted, None),
            (false, []) => {}
            (false, _) => self.close(OrderOutcomeKind::Refused, Some(told.join(". "))),
        }
    }

    pub fn done<T>(self, r: &Result<T>, said: impl FnOnce(&T) -> Option<String>) {
        match r {
            Ok(v) => {
                let said = said(v);
                self.close(OrderOutcomeKind::Accepted, said)
            }
            Err(e) => self.refused(e),
        }
    }

    pub fn cancelled(mut self, venue_order_id: &str, r: &Result<()>) {
        self.entry.venue_order_id = Some(venue_order_id.to_owned());
        self.done(r, |()| None);
    }
}

/// An order as the trader would say it.
pub fn describe(r: &OrderRequest) -> String {
    let side = match r.side {
        OrderSide::Buy => "buy",
        OrderSide::Sell => "sell",
    };
    let side = match r.outcome {
        Some(Side::Yes) => format!("{side} Yes"),
        Some(Side::No) => format!("{side} No"),
        _ => side.to_owned(),
    };
    let size = match &r.size {
        Size::Base(d) => d.to_string(),
        Size::Usd(d) => format!("${d}"),
    };
    let mut parts = vec![match &r.kind {
        OrderKind::Limit { price, .. } => format!("{side} {size} at {price}"),
        OrderKind::Market { .. } => format!("{side} {size} at market"),
        OrderKind::Stop {
            trigger_price,
            limit_price,
        } => {
            let then = limit_price.map_or("market".into(), |p| p.to_string());
            format!("{side} {size} at {then} once {trigger_price} trades")
        }
    }];
    match &r.kind {
        OrderKind::Limit { tif, .. } if *tif == TimeInForce::PostOnly => {
            parts.push("post only".into())
        }
        OrderKind::Limit { tif, .. } if *tif == TimeInForce::Ioc => parts.push("IOC".into()),
        _ => {}
    }
    if r.reduce_only {
        parts.push("only closes".into());
    }
    parts.extend(r.leverage.map(|l| format!("{l}x")));
    parts.extend(stops(r.take_profit.as_ref(), r.stop_loss.as_ref()));
    parts.join(", ")
}

fn stops(take_profit: Option<&TpSl>, stop_loss: Option<&TpSl>) -> Option<String> {
    let leg = |name, t: Option<&TpSl>| t.map(|t| format!("{name} {}", t.trigger_price));
    let legs: Vec<_> = [leg("take-profit", take_profit), leg("stop-loss", stop_loss)]
        .into_iter()
        .flatten()
        .collect();
    (!legs.is_empty()).then(|| legs.join(", "))
}

pub fn describe_stops(side: Side, tp: Option<&TpSl>, sl: Option<&TpSl>) -> String {
    let side = match side {
        Side::Short => "short",
        _ => "long",
    };
    format!("{side}: {}", stops(tp, sl).unwrap_or_default())
}

/// A venue for Desk's own robots (algos, pairs, strategies): the same venue, and every order is
/// logged. It must pass on every method of `Venue`: one left out would fall back to the trait's
/// default.
pub struct Logged {
    pub venue: Arc<dyn Venue>,
    pub log: Arc<OrderLog>,
    pub from: OrderFrom,
    pub wallet: Option<String>,
}

impl Logged {
    fn start(&self, action: OrderAction, symbol: Option<&str>, what: String) -> Started {
        FROM.sync_scope(self.from, || {
            (self.log).start(self.wallet.clone(), self.venue.id(), action, symbol, what)
        })
    }

    fn start_order(&self, req: &OrderRequest) -> Started {
        FROM.sync_scope(self.from, || {
            (self.log).start_order(self.wallet.clone(), self.venue.id(), req)
        })
    }
}

#[async_trait]
impl Venue for Logged {
    fn id(&self) -> VenueId {
        self.venue.id()
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        self.venue.markets().await
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        self.venue.tickers().await
    }
    async fn book(&self, symbol: &str) -> Result<Book> {
        self.venue.book(symbol).await
    }
    async fn candles(&self, symbol: &str, tf: &str, from: i64, to: i64) -> Result<Vec<Candle>> {
        self.venue.candles(symbol, tf, from, to).await
    }
    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        self.venue.account(owner).await
    }
    async fn events(&self) -> Result<Vec<PredictionEvent>> {
        self.venue.events().await
    }
    async fn fills(&self, owner: &Pubkey) -> Result<Vec<Fill>> {
        self.venue.fills(owner).await
    }
    async fn fills_since(&self, owner: &Pubkey, since: i64) -> Result<FillHistory> {
        self.venue.fills_since(owner, since).await
    }
    async fn funding_history(&self, symbol: &str, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        self.venue.funding_history(symbol, from, to).await
    }
    async fn funding_payments(&self, owner: &Pubkey, since: i64) -> Result<Vec<FundingPayment>> {
        self.venue.funding_payments(owner, since).await
    }
    async fn transfers(&self, owner: &Pubkey, since: i64) -> Result<Vec<Transfer>> {
        self.venue.transfers(owner, since).await
    }
    async fn run(
        &self,
        subs: watch::Receiver<Vec<Subscription>>,
        tx: tokio::sync::mpsc::Sender<Event>,
    ) -> Result<()> {
        self.venue.run(subs, tx).await
    }
    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        let line = self.start_order(req);
        let timed = TimedSigner::new(signer);
        let r = self.venue.place_order(req, &timed).await;
        line.took(&timed);
        line.order(&r);
        r
    }
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let lines: Vec<_> = reqs.iter().map(|r| self.start_order(r)).collect();
        let timed = TimedSigner::new(signer);
        let out = self.venue.place_orders(reqs, &timed).await;
        for (line, r) in lines.into_iter().zip(&out) {
            line.took(&timed);
            line.order(r);
        }
        out
    }
    async fn cancel_order(&self, symbol: &str, id: &str, signer: &dyn Signer) -> Result<()> {
        let line = self.start(OrderAction::Cancel, Some(symbol), format!("order {id}"));
        let timed = TimedSigner::new(signer);
        let r = self.venue.cancel_order(symbol, id, &timed).await;
        line.took(&timed);
        line.cancelled(id, &r);
        r
    }
    async fn set_position_tpsl(
        &self,
        symbol: &str,
        side: Side,
        tp: Option<&TpSl>,
        sl: Option<&TpSl>,
        signer: &dyn Signer,
    ) -> Result<()> {
        let what = describe_stops(side, tp, sl);
        let line = self.start(OrderAction::SetStops, Some(symbol), what);
        let timed = TimedSigner::new(signer);
        let r = (self.venue)
            .set_position_tpsl(symbol, side, tp, sl, &timed)
            .await;
        line.took(&timed);
        line.done(&r, |()| None);
        r
    }
    async fn leverage(&self, owner: &Pubkey, symbol: &str) -> Result<Option<u32>> {
        self.venue.leverage(owner, symbol).await
    }
    async fn on_book(&self, owner: &Pubkey, symbol: &str, id: &str) -> Result<Option<OnBook>> {
        self.venue.on_book(owner, symbol, id).await
    }
    async fn move_order(
        &self,
        id: &str,
        req: &OrderRequest,
        signer: &dyn Signer,
    ) -> Result<Option<OrderResult>> {
        self.venue.move_order(id, req, signer).await
    }
    async fn margin_mode(&self, owner: &Pubkey, symbol: &str) -> Result<Option<MarginMode>> {
        self.venue.margin_mode(owner, symbol).await
    }
    async fn set_margin_mode(&self, symbol: &str, mode: MarginMode, s: &dyn Signer) -> Result<()> {
        self.venue.set_margin_mode(symbol, mode, s).await
    }
    async fn move_margin(
        &self,
        symbol: &str,
        side: Side,
        usd: Decimal,
        signer: &dyn Signer,
    ) -> Result<()> {
        self.venue.move_margin(symbol, side, usd, signer).await
    }
    async fn start_twap(&self, req: &TwapRequest, signer: &dyn Signer) -> Result<String> {
        self.venue.start_twap(req, signer).await
    }
    async fn cancel_twap(&self, symbol: &str, id: &str, signer: &dyn Signer) -> Result<()> {
        self.venue.cancel_twap(symbol, id, signer).await
    }
    async fn schedule_cancel(&self, at: Option<i64>, signer: &dyn Signer) -> Result<()> {
        self.venue.schedule_cancel(at, signer).await
    }
    fn set_rpc(&self, url: &str) {
        self.venue.set_rpc(url)
    }
    async fn cancel_all(&self, symbol: Option<&str>, signer: &dyn Signer) -> Result<u32> {
        let line = self.start(OrderAction::CancelAll, symbol, ALL.into());
        let timed = TimedSigner::new(signer);
        let r = self.venue.cancel_all(symbol, &timed).await;
        line.took(&timed);
        line.done(&r, |n| Some(format!("{n} cancelled")));
        r
    }
    fn has_unguarded_fills(&self) -> bool {
        self.venue.has_unguarded_fills()
    }
    async fn guard_fills(&self, signer: Option<&dyn Signer>) -> Vec<String> {
        self.venue.guard_fills(signer).await
    }
    async fn restore_stops(
        &self,
        entries: &[SentStop],
        signer: Option<&dyn Signer>,
    ) -> Vec<(String, StopCheck)> {
        self.venue.restore_stops(entries, signer).await
    }
    async fn order_status(&self, owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        self.venue.order_status(owner, client_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("desk-orders-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn cancel(log: &Arc<OrderLog>, id: &str) -> Started {
        log.start(
            None,
            VenueId::Phoenix,
            OrderAction::Cancel,
            Some("SOL"),
            id.into(),
        )
    }

    #[tokio::test]
    async fn a_crash_mid_write_loses_only_that_line() {
        let d = dir("torn");
        let log = OrderLog::new(&d);
        cancel(&log, "a").done(&Ok(()), |()| None);
        drop(cancel(&log, "b"));
        log.read().await.unwrap();
        // half a line, as a crash leaves it
        let path = d.join(FILE);
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{raw}{{\"id\":\"x\",\"at\":1")).unwrap();

        // ids start with the millisecond, and a restart is never that fast
        std::thread::sleep(std::time::Duration::from_millis(2));
        let log = OrderLog::new(&d);
        cancel(&log, "c").done(&Ok(()), |()| None);
        let mut all = log.read().await.unwrap();
        all.sort_by(|a, b| a.what.cmp(&b.what));
        let got: Vec<_> = all.iter().map(|e| (e.what.as_str(), e.outcome)).collect();
        let want = [
            ("a", OrderOutcomeKind::Accepted),
            ("b", OrderOutcomeKind::Sent),
            ("c", OrderOutcomeKind::Accepted),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn a_full_file_is_closed_and_the_oldest_dropped() {
        let d = dir("full");
        let mut files = Files {
            path: d.join(FILE),
            open: None,
        };
        let line = format!("{}\n", "x".repeat(MAX_FILE_BYTES as usize / 2 - 1));
        for _ in 0..2 * (OLD_FILES + 4) {
            files.append(&line).unwrap();
        }
        let names = std::fs::read_dir(&d).unwrap().count();
        assert_eq!(names, OLD_FILES as usize + 1);
        assert!(std::fs::metadata(files.nth(OLD_FILES)).unwrap().len() <= MAX_FILE_BYTES);
    }

    #[test]
    fn no_key_or_signature_is_kept() {
        let sig = "5".repeat(88);
        let said = clean(&format!(
            "https://user:pw@rpc.example.com/v2/KEY?api-key=SECRET refused {sig}, api-key=abc: try \
             \"sig\":\"{sig}\" again"
        ));
        assert_eq!(
            said,
            "https://rpc.example.com/… refused [hidden] [hidden] try [hidden] again"
        );
        let long = clean(&"word ".repeat(500));
        assert!(long.chars().count() <= MAX_TEXT + 1);
    }
}
