//! Isolated margin. Phoenix has no margin setting: an isolated position lives in a child account
//! of the wallet's trader account, one market each, with its own collateral. So an order picks
//! the account it goes to, and brings its margin along in the same transaction.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use desk_model::records::Records;
use desk_model::{Decimal, Error, MarginMode, OrderRequest, OrderSide, Pubkey, Result, Side};
use phoenix_rise::ix::prelude::{
    RegisterTraderParams, SyncParentToChildParams, TransferCollateralChildToParentParams,
    TransferCollateralParams, create_register_trader_ix, create_sync_parent_to_child_ix,
    create_transfer_collateral_child_to_parent_ix, create_transfer_collateral_ix,
};
use rust_decimal::prelude::ToPrimitive;
use solana_instruction::Instruction;

use crate::Phoenix;
use crate::rest::{ApiMarket, TraderStateResponse};
use crate::tx::{Keys, OrderPlan, Trader, ix_err, spk};
use crate::units::{reject, usdc_to_micro};

/// The program's highest child index.
const LAST_CHILD: u8 = 100;
/// Where a market says nothing about its taker fee.
const TAKER_FEE: f64 = 0.001;
/// Most opening a child account may take in SOL (rent).
pub(crate) const MAX_CHILD_LAMPORTS: u64 = 40_000_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Sub {
    pub index: u8,
    /// Quote lots (micro-USDC).
    collateral: i64,
    /// Signed lots by market.
    held: HashMap<String, i64>,
    /// Venue order ids by market.
    orders: HashMap<String, HashSet<String>>,
}

impl Sub {
    fn uses(&self, symbol: &str) -> bool {
        self.held.contains_key(symbol) || self.orders.contains_key(symbol)
    }

    fn is_idle(&self) -> bool {
        self.held.is_empty() && self.orders.is_empty()
    }
}

/// The wallet's accounts, cross first when it has one.
pub(crate) fn subs_of(st: &TraderStateResponse) -> Vec<Sub> {
    let mut subs: Vec<Sub> = (st.snapshot.subaccounts.iter())
        .map(|s| Sub {
            index: s.subaccount_index,
            collateral: s.collateral.parse().unwrap_or(0),
            held: (s.positions.iter())
                .filter_map(|p| Some((p.symbol.clone(), p.base_position_lots.parse().ok()?)))
                .filter(|(_, lots)| *lots != 0)
                .collect(),
            orders: (s.orders.iter())
                .filter(|g| !g.orders.is_empty())
                .map(|g| {
                    let id = |o: &crate::rest::ApiOrder| {
                        format!("{}:{}", o.price_ticks, o.order_sequence_number)
                    };
                    (g.symbol.clone(), g.orders.iter().map(id).collect())
                })
                .collect(),
        })
        .collect();
    subs.sort_by_key(|s| s.index);
    subs
}

const FILE: &str = "phoenix-isolated.json";

#[derive(Default)]
pub(crate) struct Isolated {
    /// Markets the trader chose isolated margin for.
    chosen: Mutex<HashSet<String>>,
    records: Records,
    /// As last read.
    subs: Mutex<HashMap<Pubkey, Vec<Sub>>>,
    /// Children our own orders opened: the venue's list can be behind the chain.
    opened: Mutex<HashMap<(Pubkey, String), u8>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Isolated {
    pub fn open(dir: Option<&std::path::Path>) -> Self {
        let (records, chosen) = Records::open(dir, FILE);
        Self {
            chosen: Mutex::new(chosen),
            records,
            ..Self::default()
        }
    }

    pub fn problem(&self) -> Option<String> {
        self.records.problem().map(|_| {
            format!(
                "The markets you set to isolated margin on Phoenix could not be read ({FILE}), so \
                 they are on cross margin now. Set them again before you trade"
            )
        })
    }

    pub fn note(&self, owner: &Pubkey, st: &TraderStateResponse) {
        lock(&self.subs).insert(*owner, subs_of(st));
    }

    pub fn opened(&self, owner: &Pubkey, symbol: &str, index: u8) {
        lock(&self.opened).insert((*owner, symbol.to_owned()), index);
    }

    fn subs(&self, owner: &Pubkey) -> Vec<Sub> {
        lock(&self.subs).get(owner).cloned().unwrap_or_default()
    }

    fn wants(&self, m: &ApiMarket) -> bool {
        m.isolated_only || lock(&self.chosen).contains(&m.symbol)
    }

    /// `(child, whether it must be opened)`; None = the cross account. What is already open on
    /// the market decides before what was chosen for it.
    fn seat(&self, owner: &Pubkey, m: &ApiMarket, subs: &[Sub]) -> Result<Option<(Sub, bool)>> {
        let is_cross = |s: &&Sub| s.index == 0;
        if !m.isolated_only
            && subs
                .iter()
                .find(is_cross)
                .is_some_and(|s| s.uses(&m.symbol))
        {
            return Ok(None);
        }
        let children = || subs.iter().filter(|s| s.index > 0);
        if let Some(s) = children().find(|s| s.uses(&m.symbol)) {
            return Ok(Some((s.clone(), false)));
        }
        if !self.wants(m) {
            return Ok(None);
        }
        let opened = lock(&self.opened);
        let bare = |index| Sub {
            index,
            ..Sub::default()
        };
        if let Some(i) = opened.get(&(*owner, m.symbol.clone())) {
            let known = children().find(|s| s.index == *i && s.is_idle());
            if known.is_some() || children().all(|s| s.index != *i) {
                return Ok(Some((known.cloned().unwrap_or(bare(*i)), false)));
            }
        }
        let is_ours = |i: u8| opened.iter().any(|((o, _), n)| o == owner && *n == i);
        let idle = children().filter(|s| s.is_idle() && !is_ours(s.index));
        if let Some(s) = idle.max_by_key(|s| s.collateral) {
            return Ok(Some((s.clone(), false)));
        }
        let free = (1..=LAST_CHILD).find(|i| !is_ours(*i) && children().all(|s| s.index != *i));
        let free = free.ok_or_else(|| reject("isolated", "no isolated account is left"))?;
        Ok(Some((bare(free), true)))
    }
}

fn transfer_ix(keys: &Keys, from: Trader, to: Trader, micro: u64) -> Result<Instruction> {
    let p = TransferCollateralParams::builder()
        .trader(from.authority)
        .src_trader_account(from.pda())
        .dst_trader_account(to.pda())
        .perp_asset_map(keys.perp_asset_map)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .amount(micro)
        .build()
        .map_err(ix_err)?;
    Ok(create_transfer_collateral_ix(p).map_err(ix_err)?.into())
}

/// All of a child's collateral back to the cross account. Does nothing while the child has a
/// position or an order.
pub(crate) fn sweep_ix(keys: &Keys, child: Trader) -> Result<Instruction> {
    let p = TransferCollateralChildToParentParams::builder()
        .trader(child.authority)
        .child_trader_account(child.pda())
        .parent_trader_account(Trader::from(child.authority).pda())
        .perp_asset_map(keys.perp_asset_map)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .build()
        .map_err(ix_err)?;
    let ix = create_transfer_collateral_child_to_parent_ix(p);
    Ok(ix.map_err(ix_err)?.into())
}

fn open_child_ixs(keys: &Keys, child: Trader) -> Result<[Instruction; 2]> {
    let register = RegisterTraderParams::builder()
        .payer(child.authority)
        .trader(child.authority)
        .trader_account(child.pda())
        .max_positions(1)
        .trader_pda_index(0)
        .subaccount_index(child.index)
        .build()
        .map_err(ix_err)?;
    let sync = SyncParentToChildParams::builder()
        .trader_wallet(child.authority)
        .parent_trader_account(Trader::from(child.authority).pda())
        .child_trader_account(child.pda())
        .global_trader_index(keys.global_trader_index.clone())
        .build()
        .map_err(ix_err)?;
    Ok([
        create_register_trader_ix(register).map_err(ix_err)?.into(),
        create_sync_parent_to_child_ix(sync).map_err(ix_err)?.into(),
    ])
}

/// Micro-USDC to move in: the order's worst value over the leverage, plus its fee. Without a
/// leverage the whole value, which can't be liquidated soon.
fn margin_for(req: &OrderRequest, m: &ApiMarket, plan: &OrderPlan, child: &Sub) -> Result<u64> {
    let held = child.held.get(&m.symbol).copied().unwrap_or(0);
    let is_buy = req.side == OrderSide::Buy;
    let closes = held != 0 && (held < 0) == is_buy && held.unsigned_abs() >= plan.lots;
    if req.reduce_only || closes {
        return Ok(0);
    }
    let leverage = req.leverage.unwrap_or(1).max(1);
    let most = m.leverage_tiers.first().map_or(1.0, |t| t.max_leverage);
    if f64::from(leverage) > most {
        let what = format!("{} allows {most}x at most", m.symbol);
        return Err(reject("leverage", what));
    }
    let value = Decimal::from(plan.lots) * Decimal::from(plan.worst) * Decimal::from(m.tick_size);
    let fee = Decimal::try_from(m.taker_fee.unwrap_or(TAKER_FEE)).unwrap_or(Decimal::ZERO);
    let needs = (value / Decimal::from(leverage) + value * fee).ceil();
    let needs = needs
        .to_u64()
        .ok_or_else(|| reject("bad_size", "order too large"))?;
    let spare = if child.is_idle() {
        child.collateral.max(0) as u64
    } else {
        0
    };
    Ok(needs.saturating_sub(spare))
}

impl Phoenix {
    /// The account `req` goes to. The venue is only asked when it can be an isolated one.
    pub(crate) async fn seat(&self, m: &ApiMarket, owner: &Pubkey) -> Result<Option<(Sub, bool)>> {
        if self.isolated.wants(m) {
            self.trader_state(owner).await?;
        }
        self.isolated.seat(owner, m, &self.isolated.subs(owner))
    }

    /// Whether an order on `symbol` may go to a child account.
    pub(crate) async fn may_be_isolated(&self, symbol: &str, owner: &Pubkey) -> bool {
        let Ok((m, _)) = self.market(symbol).await else {
            return false;
        };
        let subs = self.isolated.subs(owner);
        self.isolated.wants(&m) || subs.iter().any(|s| s.index > 0 && s.uses(symbol))
    }

    /// What goes round an isolated order: its account, its margin, and the rest back.
    pub(crate) fn surround(
        &self,
        req: &OrderRequest,
        m: &ApiMarket,
        keys: &Keys,
        owner: &Pubkey,
        (child, is_new): (Sub, bool),
        plan: &mut OrderPlan,
    ) -> Result<()> {
        let trader = plan.trader;
        if is_new && req.reduce_only {
            return Err(reject("no_position", format!("no {} position", m.symbol)));
        }
        let margin = margin_for(req, m, plan, &child)?;
        let subs = self.isolated.subs(owner);
        let free = subs.iter().find(|s| s.index == 0);
        let free = free.map_or(0, |s| s.collateral.max(0) as u64);
        if margin > free {
            let usd = |n: u64| n as f64 / 1e6;
            return Err(reject(
                "margin",
                format!(
                    "this isolated order needs ${:.2} of margin and the Phoenix account has ${:.2}",
                    usd(margin),
                    usd(free)
                ),
            ));
        }
        if is_new {
            plan.before.extend(open_child_ixs(keys, trader)?);
            plan.opens_child = true;
        }
        if margin > 0 {
            let parent = Trader::from(trader.authority);
            plan.before.push(transfer_ix(keys, parent, trader, margin)?);
        }
        if !is_new {
            plan.after.push(sweep_ix(keys, trader)?);
        }
        Ok(())
    }

    /// The account that holds `symbol`'s position, or the order `id`.
    pub(crate) async fn trader_of(
        &self,
        m: &ApiMarket,
        owner: &Pubkey,
        id: Option<&str>,
    ) -> Result<Trader> {
        let find = || {
            let subs = self.isolated.subs(owner);
            let hit = subs.iter().find(|s| match id {
                Some(id) => s.orders.get(&m.symbol).is_some_and(|o| o.contains(id)),
                None => s.held.contains_key(&m.symbol),
            });
            hit.map(|s| s.index)
        };
        let mut index = find();
        if index.is_none() && self.isolated.wants(m) {
            self.trader_state(owner).await?;
            index = find();
        }
        Ok(Trader {
            authority: spk(owner),
            index: index.unwrap_or(0),
        })
    }

    pub(crate) async fn mode_of(&self, owner: &Pubkey, symbol: &str) -> Result<MarginMode> {
        let (m, _) = self.market(symbol).await?;
        let seat = self.isolated.seat(owner, &m, &self.isolated.subs(owner))?;
        Ok(match seat {
            Some(_) => MarginMode::Isolated,
            None => MarginMode::Cross,
        })
    }

    pub(crate) async fn change_mode(
        &self,
        symbol: &str,
        mode: MarginMode,
        owner: &Pubkey,
    ) -> Result<()> {
        let (m, _) = self.market(symbol).await?;
        let isolated = mode == MarginMode::Isolated;
        if m.isolated_only && !isolated {
            let what = format!("{symbol} is isolated-margin only");
            return Err(reject("isolated_only", what));
        }
        self.trader_state(owner).await?;
        let subs = self.isolated.subs(owner);
        if subs
            .iter()
            .any(|s| s.uses(symbol) && (s.index > 0) != isolated)
        {
            let what = format!("close the {symbol} position and orders first");
            return Err(reject("margin_mode", what));
        }
        let mut chosen = lock(&self.isolated.chosen);
        let mut next = chosen.clone();
        match isolated {
            true => next.insert(symbol.to_owned()),
            false => next.remove(symbol),
        };
        (self.isolated.records.save(&next))
            .map_err(|_| Error::Other(format!("margin mode not saved in {FILE}")))?;
        *chosen = next;
        Ok(())
    }

    /// One transfer between the cross account and the position's own; the program refuses to
    /// take out what the position needs.
    pub(crate) async fn margin_ixs(
        &self,
        symbol: &str,
        side: Side,
        usd: Decimal,
        owner: &Pubkey,
    ) -> Result<Vec<Instruction>> {
        let (m, keys) = self.market(symbol).await?;
        let micro = usdc_to_micro(usd.abs())?;
        self.trader_state(owner).await?;
        let subs = self.isolated.subs(owner);
        let child = subs.iter().find(|s| {
            s.index > 0 && (s.held.get(&m.symbol)).is_some_and(|n| (*n > 0) == (side == Side::Long))
        });
        let child = child.ok_or_else(|| {
            reject(
                "no_position",
                format!("no isolated {symbol} position on that side"),
            )
        })?;
        let parent = Trader::from(spk(owner));
        let child = Trader {
            index: child.index,
            ..parent
        };
        let (from, to) = if usd > Decimal::ZERO {
            (parent, child)
        } else {
            (child, parent)
        };
        Ok(vec![transfer_ix(&keys, from, to, micro)?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_choices_are_kept_and_reported() {
        let d = std::env::temp_dir().join(format!("desk-phoenix-isolated-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(FILE), r#"["SOL"]"#).unwrap();
        assert!(Isolated::open(Some(&d)).problem().is_none());
        std::fs::write(d.join(FILE), r#"["SOL"#).unwrap();
        let it = Isolated::open(Some(&d));
        assert!(it.problem().unwrap().contains("cross margin"));
        assert!(d.join(format!("{FILE}.bad")).exists());
        std::fs::remove_dir_all(d).unwrap();
    }
    use crate::tx::tests::{keys, sol_market};
    use desk_model::{OrderKind, Size, TimeInForce, TpSl};
    use serde_json::{Value, json};

    const ME: Pubkey = Pubkey([7; 32]);

    /// `(index, micro-USDC, held lots, order ids)` on SOL.
    fn state(subs: &[(u8, u64, i64, &[&str])]) -> TraderStateResponse {
        let subs: Vec<Value> = (subs.iter())
            .map(|(index, collateral, held, orders)| {
                let orders: Vec<Value> = (orders.iter())
                    .map(|id| {
                        let (ticks, seq) = id.split_once(':').unwrap();
                        json!({"orderSequenceNumber": seq, "side": "bid", "priceTicks": ticks,
                            "sizeRemainingLots": "100", "initialSizeLots": "100"})
                    })
                    .collect();
                json!({"subaccountIndex": index, "collateral": collateral.to_string(),
                    "positions": [{"symbol": "SOL", "basePositionLots": held.to_string(),
                        "entryPriceUsd": "60", "virtualQuotePositionLots": "0"}],
                    "orders": [{"symbol": "SOL", "orders": orders}]})
            })
            .collect();
        let all = json!({"snapshot": {"capabilities": {"state": "active"}, "subaccounts": subs}});
        serde_json::from_value(all).unwrap()
    }

    fn only_isolated() -> ApiMarket {
        ApiMarket {
            isolated_only: true,
            ..sol_market()
        }
    }

    #[test]
    fn an_order_goes_where_the_market_is_open_then_where_it_was_chosen() {
        let iso = Isolated::default();
        let seat = |m: &ApiMarket, subs: &[(u8, u64, i64, &[&str])]| {
            let s = iso.seat(&ME, m, &subs_of(&state(subs))).unwrap();
            s.map(|(s, is_new)| (s.index, is_new))
        };
        let (any, only) = (sol_market(), only_isolated());
        assert_eq!(seat(&any, &[(0, 9, 0, &[])]), None);
        // opened elsewhere: closing it from here must reach it
        assert_eq!(
            seat(&any, &[(0, 9, 0, &[]), (3, 5, -100, &[])]),
            Some((3, false))
        );
        assert_eq!(
            seat(&any, &[(0, 9, 0, &[]), (3, 5, 0, &["6000:1"])]),
            Some((3, false))
        );
        assert_eq!(seat(&any, &[(0, 9, 5, &[]), (3, 5, -100, &[])]), None);
        assert_eq!(seat(&only, &[(0, 9, 0, &[])]), Some((1, true)));
        assert_eq!(
            seat(&only, &[(0, 9, 0, &[]), (1, 0, 0, &[])]),
            Some((1, false))
        );
        lock(&iso.chosen).insert("SOL".into());
        assert_eq!(seat(&any, &[(0, 9, 0, &[])]), Some((1, true)));
        assert_eq!(seat(&any, &[(0, 9, 5, &[])]), None);
        // just opened, not listed yet: not opened a second time, nor taken by another market
        iso.opened(&ME, "SOL", 1);
        assert_eq!(seat(&any, &[(0, 9, 0, &[])]), Some((1, false)));
        let other = ApiMarket {
            symbol: "GOLD".into(),
            ..only_isolated()
        };
        assert_eq!(seat(&other, &[(0, 9, 0, &[])]), Some((2, true)));
    }

    fn order(leverage: Option<u32>, reduce_only: bool) -> OrderRequest {
        OrderRequest {
            client_id: "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6b".into(),
            symbol: "SOL".into(),
            side: OrderSide::Buy,
            outcome: None,
            kind: OrderKind::Limit {
                price: Decimal::from(60),
                tif: TimeInForce::Gtc,
            },
            size: Size::Base(Decimal::ONE),
            reduce_only,
            leverage,
            take_profit: None,
            stop_loss: None,
        }
    }

    fn plan(
        px: &Phoenix,
        req: &OrderRequest,
        subs: &[(u8, u64, i64, &[&str])],
    ) -> Result<OrderPlan> {
        let m = only_isolated();
        px.isolated.note(&ME, &state(subs));
        let seat = px.isolated.seat(&ME, &m, &px.isolated.subs(&ME))?.unwrap();
        let trader = Trader {
            authority: spk(&ME),
            index: seat.0.index,
        };
        let mut plan = crate::tx::order_ix(req, &m, &keys(), trader, None, None)?;
        px.surround(req, &m, &keys(), &ME, seat, &mut plan)?;
        Ok(plan)
    }

    /// The amount is the last field of the transfer's data.
    fn moved(ix: &Instruction) -> u64 {
        u64::from_le_bytes(ix.data[ix.data.len() - 8..].try_into().unwrap())
    }

    #[test]
    fn an_isolated_order_opens_its_account_and_brings_its_margin() {
        let px = Phoenix::new(Default::default());
        let rich = 1_000_000_000;
        let child = |index| Trader {
            authority: spk(&ME),
            index,
        };
        let p = plan(&px, &order(Some(5), false), &[(0, rich, 0, &[])]).unwrap();
        assert_eq!((p.before.len(), p.after.len(), p.opens_child), (3, 0, true));
        // $60 at 5x and the 0.035% taker fee
        assert_eq!(moved(&p.before[2]), 12_021_000);
        assert!(p.ix.accounts.iter().any(|a| a.pubkey == child(1).pda()));
        assert!(!p.ix.accounts.iter().any(|a| a.pubkey == child(0).pda()));

        // no leverage given: all of the value
        let p = plan(&px, &order(None, false), &[(0, rich, 0, &[])]).unwrap();
        assert_eq!(moved(&p.before[2]), 60_021_000);
        // left over from before
        let idle: &[(u8, u64, i64, &[&str])] = &[(0, rich, 0, &[]), (1, 2_021_000, 0, &[])];
        let p = plan(&px, &order(Some(5), false), idle).unwrap();
        assert_eq!((p.before.len(), moved(&p.before[0])), (1, 10_000_000));
        // closing takes no margin and gives back what is left
        let short: &[(u8, u64, i64, &[&str])] = &[(0, 0, 0, &[]), (1, 5, -100, &[])];
        for reduce_only in [true, false] {
            let p = plan(&px, &order(None, reduce_only), short).unwrap();
            assert_eq!((p.before.len(), p.after.len()), (0, 1));
        }

        let code = |r: Result<OrderPlan>| match r {
            Err(Error::Rejected { code, .. }) => code,
            _ => panic!("placed"),
        };
        let poor = plan(&px, &order(Some(5), false), &[(0, 12_000_000, 0, &[])]);
        assert_eq!(code(poor), "margin");
        let much = plan(&px, &order(Some(26), false), &[(0, rich, 0, &[])]);
        assert_eq!(code(much), "leverage");
        let none = plan(&px, &order(None, true), &[(0, rich, 0, &[])]);
        assert_eq!(code(none), "no_position");
    }

    /// The largest one: a new account, margin, the order, and both exits with their account.
    #[test]
    fn the_first_isolated_order_fits_one_transaction() {
        let px = Phoenix::new(Default::default());
        let leg = |p: u32| {
            Some(TpSl {
                trigger_price: Decimal::from(p),
                limit_price: None,
            })
        };
        for tif in [TimeInForce::Ioc, TimeInForce::Gtc] {
            let mut req = order(Some(5), false);
            req.kind = OrderKind::Limit {
                price: Decimal::from(60),
                tif,
            };
            (req.take_profit, req.stop_loss) = (leg(70), leg(50));
            let p = plan(&px, &req, &[(0, 1_000_000_000, 0, &[])]).unwrap();
            let mut ixs = p.before.clone();
            ixs.push(crate::tx::create_conditional_orders_ix(p.trader).unwrap());
            ixs.push(p.ix.clone());
            ixs.extend(p.then.clone());
            let ixs = crate::tx::with_budget(crate::tx::MAX_CU, 1, &ixs);
            let m = crate::tx::compile(&spk(&ME), &ixs, Default::default()).unwrap();
            let size = crate::tx::wire(&[[0; 64]], &crate::tx::message_bytes(&m)).len();
            assert!(size <= crate::tx::MAX_TX_BYTES, "{size} bytes");
        }
    }

    #[test]
    fn an_isolated_position_has_its_own_margin() {
        let st = state(&[(0, 500_000_000, 0, &[]), (2, 20_000_000, 100, &["6000:1"])]);
        let units = HashMap::from([("SOL".to_owned(), sol_market().units())]);
        let a = crate::rest::account_to_model(&st, &units).unwrap();
        let [p] = &a.positions[..] else { panic!() };
        assert_eq!(
            (p.margin_mode, p.margin),
            (Some(MarginMode::Isolated), 20.0)
        );
        assert_eq!(a.open_orders.len(), 1);
        assert_eq!(a.collateral_usd, Some(520.0));
    }

    /// Its exits, its cancels and its margin go to its own account.
    #[tokio::test]
    async fn what_belongs_to_a_child_is_sent_to_it() {
        let px = Phoenix::new(Default::default());
        *px.meta.lock().await = Some(std::sync::Arc::new(crate::Meta {
            markets: HashMap::from([("SOL".to_owned(), sol_market())]),
            keys: keys(),
        }));
        let subs = state(&[(0, 9, 0, &["6000:4"]), (2, 9, 100, &["6000:1"])]);
        px.isolated.note(&ME, &subs);
        let m = sol_market();
        let mut found = vec![];
        for id in [None, Some("6000:1"), Some("6000:4")] {
            found.push(px.trader_of(&m, &ME, id).await.unwrap().index);
        }
        assert_eq!(found, [2, 2, 0]);
    }
}
