//! Market data. Jupiter Predict mirrors Polymarket's CLOB (same ids, same book level for
//! level), so every read and the live feed come from Polymarket's public APIs, called from the
//! user's device. Jupiter is used only for the market list (what is tradable) and to trade.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use desk_model::{
    Book, Candle, Error, Event, Level, Market, OrderSide, PredictionQuote, Result, Side, Size,
    Subscription, Ticker, Trade, VenueId, VenueStatus,
};
use desk_polymarket::{self as pm, Clob, Gamma, WsEvent};
use rust_decimal::prelude::ToPrimitive;
use tokio::sync::{mpsc, watch};

use crate::{JupPredict, api, http::now_ms, rejected};

const V: VenueId = VenueId::JupiterPredict;

/// Jupiter's own fee: 2% of notional on every fill (fit to 43 live fills, 2026-12-08).
/// Polymarket's taker fee (`rate·C·p·(1−p)`, rate per market) is passed through on top.
pub const PROTOCOL_FEE_RATE: f64 = 0.02;

/// Polymarket ids of a Jupiter market.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ids {
    pub yes: String,
    pub condition: String,
}

pub(crate) struct Data {
    pub clob: Clob,
    pub gamma: Gamma,
    pub ws_url: String,
    /// symbol → ids. Filled from Jupiter's event list, else from Gamma on demand.
    ids: Mutex<HashMap<String, Ids>>,
    /// symbol → Polymarket taker fee rate.
    fee_rates: Mutex<HashMap<String, f64>>,
}

impl Data {
    pub fn new(clob_url: &str, gamma_url: &str, ws_url: &str) -> Self {
        Self {
            clob: Clob::new(clob_url),
            gamma: Gamma::new(gamma_url),
            ws_url: ws_url.to_owned(),
            ids: Mutex::default(),
            fee_rates: Mutex::default(),
        }
    }

    pub fn remember(&self, ids: impl IntoIterator<Item = (String, Ids)>) {
        self.ids.lock().unwrap().extend(ids);
    }

    fn known(&self, symbol: &str) -> Option<Ids> {
        self.ids.lock().unwrap().get(symbol).cloned()
    }
}

impl JupPredict {
    /// Ids of a market. Markets outside the cached list (e.g. an old position) are looked up on
    /// Gamma by id; team markets (`POLY-<n>-<idx>`) only exist in Jupiter's list.
    pub(crate) async fn ids(&self, symbol: &str) -> Result<Ids> {
        if let Some(ids) = self.data.known(symbol) {
            return Ok(ids);
        }
        if self.cached_events().await.is_ok()
            && let Some(ids) = self.data.known(symbol)
        {
            return Ok(ids);
        }
        let gamma_id = symbol
            .strip_prefix("POLY-")
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| rejected("unknown_market", format!("unknown market {symbol}")))?;
        let m = self.data.gamma.market(gamma_id).await?;
        let ids = Ids {
            yes: m.tokens[0].clone(),
            condition: m.condition_id,
        };
        self.data
            .fee_rates
            .lock()
            .unwrap()
            .insert(symbol.to_owned(), m.fee_rate);
        self.data.remember([(symbol.to_owned(), ids.clone())]);
        Ok(ids)
    }

    async fn fee_rate(&self, symbol: &str, ids: &Ids) -> Result<f64> {
        if let Some(r) = self.data.fee_rates.lock().unwrap().get(symbol) {
            return Ok(*r);
        }
        let r = self
            .data
            .gamma
            .market_by_condition(&ids.condition)
            .await?
            .fee_rate;
        self.data
            .fee_rates
            .lock()
            .unwrap()
            .insert(symbol.to_owned(), r);
        Ok(r)
    }

    /// Live quote for one market: Yes midpoint from the CLOB.
    pub(crate) async fn read_ticker(&self, symbol: &str) -> Result<Ticker> {
        let ids = self.ids(symbol).await?;
        let prices = self
            .data
            .clob
            .best_prices(std::slice::from_ref(&ids.yes))
            .await?;
        let (bid, ask) = prices.get(&ids.yes).copied().unwrap_or_default();
        let last = mid(bid, ask).ok_or_else(|| Error::Decode(format!("{symbol}: no prices")))?;
        Ok(api::ticker_of(symbol, last, now_ms()))
    }

    /// Midpoints of every listed market (markets without a two-sided book are left out).
    pub(crate) async fn read_tickers(&self) -> Result<Vec<Ticker>> {
        let events = self.cached_events().await?;
        let listed: Vec<(String, String)> = events
            .iter()
            .flat_map(|e| &e.markets)
            .filter_map(|m| Some((m.symbol.clone(), self.data.known(&m.symbol)?.yes)))
            .collect();
        let tokens: Vec<String> = listed.iter().map(|(_, t)| t.clone()).collect();
        let mids = self.data.clob.midpoints(&tokens).await?;
        let now = now_ms();
        Ok(listed
            .iter()
            .filter_map(|(sym, tok)| Some(api::ticker_of(sym, *mids.get(tok)?, now)))
            .collect())
    }

    pub(crate) async fn read_book(&self, symbol: &str) -> Result<Book> {
        let ids = self.ids(symbol).await?;
        Ok(to_book(&self.data.clob.book(&ids.yes).await?))
    }

    /// Midpoint history bucketed to OHLC (volume 0).
    pub(crate) async fn read_candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        let step =
            api::interval_secs(interval).ok_or_else(|| rejected("bad_interval", interval))?;
        let ids = self.ids(symbol).await?;
        let fidelity = (step / 60).max(1) as u32;
        let pts = self
            .data
            .clob
            .price_history(&ids.yes, from, to, fidelity)
            .await?;
        Ok(api::bucket(pts, step, from, to))
    }

    /// Order preview from the live book and both fees. Buys: `Size::Usd` deposit; sells:
    /// `Size::Base` contracts (same as `place_order`).
    pub async fn quote(
        &self,
        symbol: &str,
        side: OrderSide,
        outcome: Side,
        size: &Size,
    ) -> Result<PredictionQuote> {
        let ids = self.ids(symbol).await?;
        let (book, rate) =
            tokio::try_join!(self.data.clob.book(&ids.yes), self.fee_rate(symbol, &ids))?;
        let yes = match outcome {
            Side::Yes => true,
            Side::No => false,
            _ => return Err(rejected("bad_outcome", "outcome must be Yes or No")),
        };
        let amount = |d: &rust_decimal::Decimal| {
            d.to_f64()
                .filter(|x| *x > 0.0)
                .ok_or_else(|| rejected("bad_size", "size must be positive"))
        };
        // The No book is the Yes book seen from the other side: No asks = 1 − Yes bids.
        match (side, size) {
            (OrderSide::Buy, Size::Usd(d)) => {
                let asks = if yes {
                    side_of(&book.asks, false)
                } else {
                    side_of(&book.bids, true)
                };
                Ok(quote_buy(&asks, amount(d)?, rate))
            }
            (OrderSide::Sell, Size::Base(c)) => {
                let bids = if yes {
                    side_of(&book.bids, false)
                } else {
                    side_of(&book.asks, true)
                };
                Ok(quote_sell(&bids, amount(c)?, rate))
            }
            _ => Err(rejected(
                "bad_size",
                "buys are sized in USD, sells in shares",
            )),
        }
    }
}

fn mid(bid: Option<f64>, ask: Option<f64>) -> Option<f64> {
    match (bid, ask) {
        (Some(b), Some(a)) => Some((b + a) / 2.0),
        (Some(x), None) | (None, Some(x)) => Some(x),
        _ => None,
    }
}

/// Levels best-first as `(price, size)`; `flip` turns Yes prices into No prices.
fn side_of(levels: &[pm::Level], flip: bool) -> Vec<(f64, f64)> {
    levels
        .iter()
        .map(|l| (if flip { 1.0 - l.price } else { l.price }, l.size))
        .collect()
}

pub(crate) fn to_book(b: &pm::Book) -> Book {
    let lv = |l: &pm::Level| Level {
        price: l.price,
        size: l.size,
        venue: V,
    };
    Book {
        bids: b.bids.iter().map(lv).collect(),
        asks: b.asks.iter().map(lv).collect(),
        updated_at: b.ts_ms,
    }
}

/// `(protocol, venue)` fee of one fill of `c` contracts at price `p`.
pub fn fees(c: f64, p: f64, venue_rate: f64) -> (f64, f64) {
    (PROTOCOL_FEE_RATE * c * p, venue_rate * c * p * (1.0 - p))
}

#[derive(Default)]
struct Fill {
    contracts: f64,
    notional: f64,
    protocol: f64,
    venue: f64,
}

impl Fill {
    fn add(&mut self, c: f64, p: f64, rate: f64) {
        let (pf, vf) = fees(c, p, rate);
        self.contracts += c;
        self.notional += c * p;
        self.protocol += pf;
        self.venue += vf;
    }

    fn quote(self, best: Option<f64>, total: f64, partial: bool) -> PredictionQuote {
        let avg = if self.contracts > 0.0 {
            self.notional / self.contracts
        } else {
            0.0
        };
        let slippage_bps = match best {
            Some(b) if b > 0.0 && self.contracts > 0.0 => ((avg - b).abs() / b) * 1e4,
            _ => 0.0,
        };
        PredictionQuote {
            contracts: self.contracts,
            avg_price: avg,
            notional_usd: self.notional,
            protocol_fee_usd: self.protocol,
            venue_fee_usd: self.venue,
            fee_usd: self.protocol + self.venue,
            total_usd: total,
            slippage_bps,
            max_payout_usd: self.contracts,
            partial,
        }
    }
}

/// Spend `deposit` (fees included) up the asks, best first. Fees per level (≈ per fill).
pub(crate) fn quote_buy(asks: &[(f64, f64)], deposit: f64, rate: f64) -> PredictionQuote {
    let mut fill = Fill::default();
    let mut left = deposit;
    for &(p, size) in asks {
        if left <= 0.0 {
            break;
        }
        let (pf, vf) = fees(1.0, p, rate);
        let all_in = p + pf + vf; // cost of one contract at this level
        let c = size.min(left / all_in);
        fill.add(c, p, rate);
        left -= c * all_in;
    }
    let partial = left > 1e-9;
    let spent = fill.notional + fill.protocol + fill.venue;
    fill.quote(asks.first().map(|l| l.0), spent, partial)
}

/// Sell `contracts` down the bids, best first.
pub(crate) fn quote_sell(bids: &[(f64, f64)], contracts: f64, rate: f64) -> PredictionQuote {
    let mut fill = Fill::default();
    let mut left = contracts;
    for &(p, size) in bids {
        if left <= 0.0 {
            break;
        }
        let c = size.min(left);
        fill.add(c, p, rate);
        left -= c;
    }
    let partial = left > 1e-9;
    let received = fill.notional - fill.protocol - fill.venue;
    fill.quote(bids.first().map(|l| l.0), received, partial)
}

/// Market-data side of `Venue::run`, or the feed status (`None` = nothing subscribed).
pub(crate) enum Msg {
    Event(Box<Event>),
    Feed(Option<VenueStatus>),
}

/// What the UI asked for, by symbol.
#[derive(Default)]
struct Wanted {
    books: HashSet<String>,
    tickers: HashSet<String>,
    trades: HashSet<String>,
    candles: HashMap<String, HashSet<String>>,
}

/// Live market data: one Polymarket WebSocket for every subscribed market. Books come from it
/// directly; tickers and the live candle follow the book midpoint; trades from its prints.
pub(crate) async fn run_market(
    v: &JupPredict,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Msg>,
) {
    let (want_tx, want_rx) = watch::channel(HashSet::<String>::new());
    let (ws_tx, mut ws_rx) = mpsc::channel(256);
    let stream = pm::market_stream(v.data.ws_url.clone(), want_rx, ws_tx);
    tokio::pin!(stream);

    let mut wanted = Wanted::default();
    let mut syms_of: HashMap<String, Vec<String>> = HashMap::new(); // token → symbols
    let mut last_book: HashMap<String, pm::Book> = HashMap::new(); // by token
    let mut last_mid: HashMap<String, f64> = HashMap::new(); // by symbol
    let mut bars: HashMap<(String, String), Candle> = HashMap::new(); // (symbol, interval)
    let mut feed: Option<VenueStatus> = None;

    subs.mark_changed(); // handle the initial set like any change
    loop {
        tokio::select! {
            r = subs.changed() => {
                if r.is_err() {
                    return;
                }
                let next = subs.borrow_and_update().clone();
                let (w, tokens) = resolve(v, &next).await;
                // Seed new live candles with the current bar so updates don't reset its open.
                for (sym, ivs) in &w.candles {
                    for iv in ivs {
                        let key = (sym.clone(), iv.clone());
                        if bars.contains_key(&key) {
                            continue;
                        }
                        let step = api::interval_secs(iv).unwrap_or(60);
                        let now = now_ms() / 1000;
                        if let Ok(mut c) = v.read_candles(sym, iv, now - 2 * step, now).await
                            && let Some(bar) = c.pop()
                        {
                            bars.insert(key, bar);
                        }
                    }
                }
                bars.retain(|(s, iv), _| w.candles.get(s).is_some_and(|i| i.contains(iv)));
                last_mid.retain(|s, _| w.tickers.contains(s) || w.candles.contains_key(s));
                syms_of = tokens;
                last_book.retain(|t, _| syms_of.contains_key(t));
                // Late subs on a token already streaming: replay what is known now.
                for (tok, book) in &last_book {
                    for sym in &syms_of[tok] {
                        if w.books.contains(sym) && !wanted.books.contains(sym)
                            && send(&tx, book_event(sym, book)).await.is_err()
                        {
                            return;
                        }
                    }
                }
                wanted = w;
                let want: HashSet<String> = syms_of.keys().cloned().collect();
                let next_feed = if want.is_empty() { None } else { feed.or(Some(VenueStatus::Stale)) };
                if next_feed != feed {
                    feed = next_feed;
                    if tx.send(Msg::Feed(feed)).await.is_err() {
                        return;
                    }
                }
                want_tx.send_replace(want);
            }
            ev = ws_rx.recv() => {
                let Some(ev) = ev else { return };
                let msgs = match ev {
                    WsEvent::Connected => {
                        feed = Some(VenueStatus::Ok);
                        vec![Msg::Feed(feed)]
                    }
                    WsEvent::Disconnected => {
                        feed = Some(VenueStatus::Stale);
                        vec![Msg::Feed(feed)]
                    }
                    WsEvent::Book(b) => {
                        let out = on_book(&b, &syms_of, &wanted, &mut last_mid, &mut bars);
                        last_book.insert(b.token.clone(), b);
                        out
                    }
                    WsEvent::Trade { token, price, size, side, ts_ms } => syms_of
                        .get(&token)
                        .into_iter()
                        .flatten()
                        .filter(|s| wanted.trades.contains(*s))
                        .map(|s| {
                            Msg::Event(Box::new(Event::Trades {
                                market_id: Market::make_id(V, s),
                                trades: vec![Trade {
                                    price,
                                    size,
                                    side,
                                    time: ts_ms,
                                    liquidation: false,
                                    usd: None,
                                    trader: None,
                                    tx: None,
                                }],
                            }))
                        })
                        .collect(),
                };
                for m in msgs {
                    if tx.send(m).await.is_err() {
                        return;
                    }
                }
            }
            _ = &mut stream => return,
            _ = tx.closed() => return,
        }
    }
}

async fn send(tx: &mpsc::Sender<Msg>, ev: Event) -> std::result::Result<(), ()> {
    tx.send(Msg::Event(Box::new(ev))).await.map_err(|_| ())
}

fn book_event(sym: &str, b: &pm::Book) -> Event {
    Event::Book {
        market_id: Market::make_id(V, sym),
        book: to_book(b),
    }
}

/// Splits the market subs by kind and maps each symbol to its Yes token. Symbols that can't
/// be resolved are skipped (logged); they get no data rather than blocking the rest.
async fn resolve(v: &JupPredict, subs: &[Subscription]) -> (Wanted, HashMap<String, Vec<String>>) {
    let mut w = Wanted::default();
    let mut syms: HashSet<String> = HashSet::new();
    for s in subs {
        match s {
            Subscription::Book { symbol } => w.books.insert(symbol.clone()),
            Subscription::Ticker { symbol } => w.tickers.insert(symbol.clone()),
            Subscription::Trades { symbol } => w.trades.insert(symbol.clone()),
            Subscription::Candles { symbol, interval } => w
                .candles
                .entry(symbol.clone())
                .or_default()
                .insert(interval.clone()),
            Subscription::Account { .. } => continue,
        };
        syms.insert(s_symbol(s).to_owned());
    }
    let mut tokens: HashMap<String, Vec<String>> = HashMap::new();
    for sym in syms {
        match v.ids(&sym).await {
            Ok(ids) => tokens.entry(ids.yes).or_default().push(sym),
            Err(e) => tracing::warn!("jup-predict: no Polymarket token for {sym}: {e}"),
        }
    }
    (w, tokens)
}

fn s_symbol(s: &Subscription) -> &str {
    match s {
        Subscription::Book { symbol }
        | Subscription::Ticker { symbol }
        | Subscription::Trades { symbol }
        | Subscription::Candles { symbol, .. } => symbol,
        Subscription::Account { .. } => "",
    }
}

/// Book update → book events, plus ticker and live candles when the midpoint moved.
fn on_book(
    b: &pm::Book,
    syms_of: &HashMap<String, Vec<String>>,
    w: &Wanted,
    last_mid: &mut HashMap<String, f64>,
    bars: &mut HashMap<(String, String), Candle>,
) -> Vec<Msg> {
    let mut out = vec![];
    let now = now_ms();
    for sym in syms_of.get(&b.token).into_iter().flatten() {
        if w.books.contains(sym) {
            out.push(Msg::Event(Box::new(book_event(sym, b))));
        }
        let Some(m) = b.mid() else { continue };
        if last_mid.insert(sym.clone(), m) == Some(m) {
            continue;
        }
        if w.tickers.contains(sym) {
            out.push(Msg::Event(Box::new(Event::Ticker(api::ticker_of(
                sym, m, now,
            )))));
        }
        for iv in w.candles.get(sym).into_iter().flatten() {
            let step = api::interval_secs(iv).unwrap_or(60);
            let t = now / 1000;
            let open = t - t.rem_euclid(step);
            let bar = bars
                .entry((sym.clone(), iv.clone()))
                .and_modify(|c| {
                    if c.time == open {
                        c.high = c.high.max(m);
                        c.low = c.low.min(m);
                        c.close = m;
                    } else {
                        *c = Candle {
                            time: open,
                            open: c.close,
                            high: c.close.max(m),
                            low: c.close.min(m),
                            close: m,
                            volume: 0.0,
                        };
                    }
                })
                .or_insert(Candle {
                    time: open,
                    open: m,
                    high: m,
                    low: m,
                    close: m,
                    volume: 0.0,
                });
            out.push(Msg::Event(Box::new(Event::Candle {
                market_id: Market::make_id(V, sym),
                interval: iv.clone(),
                candle: bar.clone(),
            })));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn fees_match_live_fills() {
        // (contracts, avg price, venue rate) → total fee, from public Jupiter fills.
        for (c, p, r, fee) in [
            (9.6, 0.60, 0.05, 0.2304),
            (19.48, 0.50, 0.01, 0.2435),
            (4940.0, 0.001, 0.01, 0.14815),
        ] {
            let (pf, vf) = fees(c, p, r);
            assert!(
                (pf + vf - fee).abs() < 2e-5,
                "{c}@{p}: {} vs {fee}",
                pf + vf
            );
        }
    }

    #[test]
    fn buy_spends_the_deposit_including_fees() {
        // $10 at a flat 0.50 ask, rate 0.01: one contract costs 0.5 + 0.01 + 0.0025.
        let q = quote_buy(&[(0.50, 1_000.0)], 10.0, 0.01);
        assert!(close(q.contracts, 10.0 / 0.5125));
        assert!(close(q.total_usd, 10.0));
        assert!(close(q.fee_usd, q.total_usd - q.notional_usd));
        assert!(close(q.max_payout_usd, q.contracts));
        assert!(!q.partial && q.slippage_bps == 0.0);
    }

    #[test]
    fn buy_walks_levels_and_reports_slippage_and_partial() {
        let asks = [(0.40, 10.0), (0.50, 10.0)];
        let q = quote_buy(&asks, 100.0, 0.0);
        assert!(q.partial, "only 20 contracts on the book");
        assert!(close(q.contracts, 20.0));
        assert!(close(q.avg_price, 0.45));
        assert!(close(q.slippage_bps, 1250.0));
        assert!(close(q.total_usd, 9.0 * 1.02));
    }

    #[test]
    fn sell_receives_notional_minus_fees() {
        let q = quote_sell(&[(0.60, 5.0), (0.55, 100.0)], 9.6, 0.05);
        assert!(close(q.contracts, 9.6));
        let notional = 5.0 * 0.60 + 4.6 * 0.55;
        assert!(close(q.notional_usd, notional));
        assert!(close(q.total_usd, notional - q.fee_usd));
        assert!(!q.partial);
    }

    #[test]
    fn no_outcome_uses_the_flipped_yes_book() {
        let yes_bids = [pm::Level {
            price: 0.379,
            size: 50.0,
        }];
        let no_asks = side_of(&yes_bids, true);
        assert!(close(no_asks[0].0, 0.621));
        assert_eq!(no_asks[0].1, 50.0);
    }
}
