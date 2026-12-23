//! Solana side: JSON-RPC, instruction builders (orders, cancel, register, collateral),
//! v0 tx assembly, priority fees, send + confirm, error mapping, fill parsing.

use std::str::FromStr;
use std::sync::RwLock;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desk_model::{
    Decimal, Error, OrderKind, OrderRequest, OrderResult, OrderSide, OrderStatus, Result,
    SignPurpose, Signer, Size, TimeInForce, TpSl,
};
use phoenix_rise::core::events::{
    ParsedInstructionEvents, RpcInnerInstructionGroup, RpcInnerInstructionView, RpcInstructionView,
    parse_events_from_rpc_instructions,
};
use phoenix_rise::events::MarketEvent;
use phoenix_rise::ix::diagnostics::decode_program_error;
use phoenix_rise::ix::prelude::{
    CancelId, CancelOrdersByIdParams, ConditionalOrders, CreateConditionalOrdersAccountParams,
    DepositFundsParams, Direction, EmberDepositParams, EmberWithdrawParams, LimitOrderParams,
    MarketOrderParams, OrderFlags, PHOENIX_PROGRAM_ID, PlaceLimitOrderWithConditionalsParams,
    PlacePositionConditionalOrderParams, Side as PxSide, SplApproveParams, StopLossOrderKind,
    SyncNativeParams, TriggerOrderParams, WithdrawFundsParams, WithdrawNativeSolAction,
    WithdrawNativeSolParams, create_associated_token_account_idempotent_ix,
    create_cancel_orders_by_id_ix, create_create_conditional_orders_account_ix,
    create_deposit_funds_ix, create_deposit_native_sol_ixs, create_ember_deposit_ix,
    create_ember_withdraw_ix, create_place_limit_order_ix,
    create_place_limit_order_with_conditionals_ix, create_place_market_order_ix,
    create_place_position_conditional_order_ix, create_spl_approve_ix, create_withdraw_funds_ix,
    create_withdraw_native_sol_ix, get_associated_token_address, get_conditional_orders_address,
    get_ember_state_address, get_trader_address, usdc_mint,
};
use rust_decimal::prelude::ToPrimitive;
use serde::Deserialize;
use serde_json::{Value, json};
use solana_compute_budget_interface::ComputeBudgetInstruction;
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::{VersionedMessage, v0};
use solana_pubkey::Pubkey as SPubkey;

use crate::rest::{ApiMarket, ExchangeKeys, net_err};
use crate::units::{Round, Units, reject, sol_to_lamports, usdc_to_micro};

pub const MAX_CU: u32 = 1_400_000;
/// Floor from research §11 (observed fills paid 855–46,794 µlamports/CU).
pub const MIN_PRIORITY_FEE: u64 = 1_000;
/// Default market-order price cap when the request has no slippage.
pub const DEFAULT_SLIPPAGE_BPS: u32 = 100;
const MAX_SLIPPAGE_BPS: u32 = 5_000;

pub fn spk(pk: &desk_model::Pubkey) -> SPubkey {
    SPubkey::new_from_array(pk.0)
}

pub fn parse_pk(s: &str) -> Result<SPubkey> {
    SPubkey::from_str(s).map_err(|e| Error::Decode(format!("pubkey {s}: {e}")))
}

pub(crate) fn ix_err(e: impl std::fmt::Display) -> Error {
    reject("build", e.to_string())
}

/// Cross-margin trader PDA (pda_index 0 is the only one activatable while gated).
pub fn trader_pda(authority: &SPubkey) -> SPubkey {
    get_trader_address(authority, 0, 0)
}

/// Whose collateral an order uses: the wallet's cross account (0) or an isolated child of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trader {
    pub authority: SPubkey,
    pub index: u8,
}

impl Trader {
    pub fn pda(&self) -> SPubkey {
        get_trader_address(&self.authority, 0, self.index)
    }
}

impl From<SPubkey> for Trader {
    fn from(authority: SPubkey) -> Self {
        Self {
            authority,
            index: 0,
        }
    }
}

/// Exchange account keys parsed once.
#[derive(Debug, Clone)]
pub struct Keys {
    pub canonical_mint: SPubkey,
    pub global_vault: SPubkey,
    pub perp_asset_map: SPubkey,
    pub global_trader_index: Vec<SPubkey>,
    pub active_trader_buffer: Vec<SPubkey>,
    pub withdraw_queue: SPubkey,
}

impl Keys {
    pub fn parse(k: &ExchangeKeys) -> Result<Self> {
        let v = |xs: &[String]| xs.iter().map(|s| parse_pk(s)).collect::<Result<Vec<_>>>();
        Ok(Self {
            canonical_mint: parse_pk(&k.canonical_mint)?,
            global_vault: parse_pk(&k.global_vault)?,
            perp_asset_map: parse_pk(&k.perp_asset_map)?,
            global_trader_index: v(&k.global_trader_index)?,
            active_trader_buffer: v(&k.active_trader_buffer)?,
            withdraw_queue: parse_pk(&k.withdraw_queue)?,
        })
    }
}

// ---------- client order id ----------

/// Desk client id -> Phoenix u128: a UUID (with or without dashes) maps 1:1, anything else is
/// FNV-1a-128 hashed so it is still deterministic.
pub fn client_order_id(id: &str) -> u128 {
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    if hex.len() == 32
        && let Ok(v) = u128::from_str_radix(&hex, 16)
    {
        return v;
    }
    let mut h: u128 = 0x6c62272e07bb014262b821756295c58d;
    for b in id.bytes() {
        h ^= b as u128;
        h = h.wrapping_mul(0x0000000001000000000000000000013B);
    }
    h
}

// ---------- order instructions ----------

pub struct OrderPlan {
    pub trader: Trader,
    /// An isolated order's account and margin; empty for a cross one.
    pub before: Vec<Instruction>,
    pub ix: Instruction,
    /// Taking orders with TP/SL: the position conditional, placed after the fill in the same tx.
    pub then: Option<Instruction>,
    /// An isolated order's unused margin back.
    pub after: Vec<Instruction>,
    pub lots: u64,
    /// Highest price in ticks its margin must cover.
    pub worst: u64,
    /// `before` opens the account.
    pub opens_child: bool,
}

impl TriggerPair {
    /// The legs it sets, so the ones it replaces.
    pub fn directions(&self) -> Vec<Direction> {
        let legs = [
            self.greater.map(|_| Direction::GreaterThan),
            self.less.map(|_| Direction::LessThan),
        ];
        legs.into_iter().flatten().collect()
    }
}

/// Legs of the open position that `req`'s own take-profit / stop-loss replaces: both would fire
/// otherwise. An opposite position's legs are left alone, it may survive the order.
pub fn replaced_legs(req: &OrderRequest, m: &ApiMarket, data: &[u8]) -> Result<Vec<ActiveLeg>> {
    let long = req.side == OrderSide::Buy;
    let u = m.units();
    let Some(pair) = trigger_pair(req.take_profit.as_ref(), req.stop_loss.as_ref(), long, &u)?
    else {
        return Ok(vec![]);
    };
    let mut legs = active_legs(data, asset_id(m)?, &pair.directions())?;
    legs.retain(|l| l.buys != long);
    Ok(legs)
}

impl OrderPlan {
    pub fn ixs(&self) -> Vec<Instruction> {
        std::iter::once(self.ix.clone())
            .chain(self.then.clone())
            .collect()
    }
}

/// Orders packed into one tx by `place_orders`. Bound by CU, not size: a limit order simulated
/// at 0.5–0.65M CU on a busy mainnet trader (2026-12-08, `live_simulate_packed_scale`), so 2 fit
/// under `MAX_CU` and 3 ran out. Simulation still runs before Touch ID, so an over-budget pair is
/// refused unsent.
/// ponytail: fixed count; pack by simulated CU if lighter accounts should take more per tx.
pub const MAX_ORDERS_PER_TX: usize = 2;
/// Solana packet limit for a serialized transaction.
pub const MAX_TX_BYTES: usize = 1232;

/// `ref_ticks` = best opposite price in ticks; needed only for market orders.
/// `last_valid_slot` applies to taking orders (market / IOC) only: on a resting order it is the
/// order's own expiry, which would silently cancel a GTC. Resting orders are bounded by the
/// tx blockhash window instead.
pub fn order_ix(
    req: &OrderRequest,
    m: &ApiMarket,
    keys: &Keys,
    trader: impl Into<Trader>,
    ref_ticks: Option<u64>,
    last_valid_slot: Option<u64>,
) -> Result<OrderPlan> {
    let trader = trader.into();
    let authority = trader.authority;
    if m.market_status != "active" {
        return Err(reject(
            "market_status",
            format!("{} is {}", m.symbol, m.market_status),
        ));
    }
    if m.isolated_only && trader.index == 0 {
        return Err(reject("16390", format!("{} is isolated-only", m.symbol)));
    }
    let u = m.units();
    let lots = match &req.size {
        Size::Base(s) => u.size_to_lots(*s)?,
        Size::Usd(_) => return Err(reject("unsupported_size", "Phoenix orders take base size")),
    };
    let buy = req.side == OrderSide::Buy;
    let side = if buy { PxSide::Bid } else { PxSide::Ask };
    let flags = if req.reduce_only {
        OrderFlags::ReduceOnly
    } else {
        OrderFlags::None
    };
    let coid = client_order_id(&req.client_id);
    let trader_account = trader.pda();
    let orderbook = parse_pk(&m.market_pubkey)?;
    let spline = parse_pk(&m.spline_pubkey)?;

    let market = |cap_ticks: u64| -> Result<Instruction> {
        let mut b = MarketOrderParams::builder();
        if let Some(s) = last_valid_slot {
            b = b.last_valid_slot(s);
        }
        let p = b
            .trader(authority)
            .trader_account(trader_account)
            .subaccount_index(trader.index)
            .perp_asset_map(keys.perp_asset_map)
            .orderbook(orderbook)
            .spline_collection(spline)
            .global_trader_index(keys.global_trader_index.clone())
            .active_trader_buffer(keys.active_trader_buffer.clone())
            .side(side)
            .price_in_ticks(cap_ticks)
            .num_base_lots(lots)
            .client_order_id(coid)
            .order_flags(flags)
            .symbol(m.symbol.clone())
            .build()
            .map_err(ix_err)?;
        Ok(create_place_market_order_ix(p).map_err(ix_err)?.into())
    };

    let triggers = trigger_pair(req.take_profit.as_ref(), req.stop_loss.as_ref(), buy, &u)?;
    if req.reduce_only && triggers.is_some() {
        return Err(reject(
            "local_tpsl",
            "TP/SL can't be attached to a reduce-only order",
        ));
    }
    let taking = |ix: Instruction| -> Result<(Instruction, Option<Instruction>)> {
        let then = triggers
            .map(|t| position_tpsl_ix(m, keys, trader, t, None))
            .transpose()?;
        Ok((ix, then))
    };

    let worst;
    let (ix, then) = match &req.kind {
        OrderKind::Stop { .. } => {
            return Err(reject(
                "unsupported",
                "Phoenix has no stop entry orders: its conditional orders only close an open position (use TP/SL)",
            ));
        }
        OrderKind::Market { slippage_bps } => {
            let bps = slippage_bps.unwrap_or(DEFAULT_SLIPPAGE_BPS);
            if !(1..=MAX_SLIPPAGE_BPS).contains(&bps) {
                let why = format!("slippage {bps} bps outside 1..={MAX_SLIPPAGE_BPS}");
                return Err(reject("local_slippage", why));
            }
            let r = ref_ticks.ok_or_else(|| reject("no_liquidity", "empty book side"))?;
            let cap = slippage_cap(r, bps, buy);
            worst = cap.max(r);
            taking(market(cap)?)?
        }
        OrderKind::Limit { price, tif } => {
            // Passive rounding: never bid above / offer below what the user typed.
            let ticks = u.price_to_ticks(*price, if buy { Round::Down } else { Round::Up })?;
            worst = ticks;
            match tif {
                TimeInForce::Ioc => taking(market(ticks)?)?,
                TimeInForce::Gtc | TimeInForce::PostOnly => {
                    let mut b = LimitOrderParams::builder()
                        .trader(authority)
                        .trader_account(trader_account)
                        .subaccount_index(trader.index)
                        .perp_asset_map(keys.perp_asset_map)
                        .orderbook(orderbook)
                        .spline_collection(spline)
                        .global_trader_index(keys.global_trader_index.clone())
                        .active_trader_buffer(keys.active_trader_buffer.clone())
                        .side(side)
                        .price_in_ticks(ticks)
                        .num_base_lots(lots)
                        .client_order_id(coid)
                        .order_flags(flags)
                        .symbol(m.symbol.clone());
                    if *tif == TimeInForce::PostOnly {
                        // slide=false: reject on cross (24577) instead of silently repricing.
                        b = b.post_only(false);
                    }
                    let params = b.build().map_err(ix_err)?;
                    let ix = match triggers {
                        Some(t) => limit_with_tpsl_ix(&params, trader, t)?,
                        None => create_place_limit_order_ix(params).map_err(ix_err)?.into(),
                    };
                    (ix, None)
                }
            }
        }
    };
    Ok(OrderPlan {
        trader,
        before: vec![],
        ix,
        then,
        after: vec![],
        lots,
        worst,
        opens_child: false,
    })
}

// ---------- TP/SL (conditional orders) ----------

/// Rent-bearing per-trader account holding conditional orders (SDK default size).
pub const CONDITIONAL_ORDERS_CAPACITY: u8 = 8;
/// Worst fill for a market-style TP/SL leg, from its trigger (SDK default).
pub const TPSL_MARKET_SLIPPAGE_BPS: u32 = 1_000;
const CONDITIONAL_ID_PREFIX: &str = "cond:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    TakeProfit,
    StopLoss,
}

/// Closing a long sells: TP fires above the trigger, SL below. Shorts mirror.
pub fn leg_direction(leg: Leg, long: bool) -> Direction {
    match (leg, long) {
        (Leg::TakeProfit, true) | (Leg::StopLoss, false) => Direction::GreaterThan,
        _ => Direction::LessThan,
    }
}

/// `venue_order_id` of a TP/SL row: "cond:gt" / "cond:lt" (symbol travels separately).
pub fn conditional_order_id(direction: Direction) -> String {
    let d = match direction {
        Direction::GreaterThan => "gt",
        Direction::LessThan => "lt",
    };
    format!("{CONDITIONAL_ID_PREFIX}{d}")
}

/// `Ok(None)` = not a TP/SL id (a resting-order id).
pub fn parse_conditional_order_id(id: &str) -> Result<Option<Direction>> {
    let Some(d) = id.strip_prefix(CONDITIONAL_ID_PREFIX) else {
        return Ok(None);
    };
    match d {
        "gt" => Ok(Some(Direction::GreaterThan)),
        "lt" => Ok(Some(Direction::LessThan)),
        _ => Err(reject("bad_order_id", id)),
    }
}

/// Greater- and less-than legs of one conditional order. At least one is set.
#[derive(Debug, Clone, Copy)]
pub struct TriggerPair {
    pub greater: Option<TriggerOrderParams>,
    pub less: Option<TriggerOrderParams>,
}

/// `None` when neither leg is given. `long` = the position the legs protect.
pub fn trigger_pair(
    take_profit: Option<&TpSl>,
    stop_loss: Option<&TpSl>,
    long: bool,
    u: &Units,
) -> Result<Option<TriggerPair>> {
    let mut pair = TriggerPair {
        greater: None,
        less: None,
    };
    for (leg, req) in [(Leg::TakeProfit, take_profit), (Leg::StopLoss, stop_loss)] {
        let Some(req) = req else { continue };
        let t = trigger_params(req, leg, long, u)?;
        match t.trigger_direction() {
            Direction::GreaterThan => pair.greater = Some(t),
            Direction::LessThan => pair.less = Some(t),
        }
    }
    Ok((pair.greater.is_some() || pair.less.is_some()).then_some(pair))
}

/// Prices round passive for the closing side; no limit = IOC capped at
/// `TPSL_MARKET_SLIPPAGE_BPS` past the trigger.
fn trigger_params(req: &TpSl, leg: Leg, long: bool, u: &Units) -> Result<TriggerOrderParams> {
    let closing_buy = !long;
    let round = if closing_buy { Round::Down } else { Round::Up };
    let trigger = u.price_to_ticks(req.trigger_price, round)?;
    let (kind, execution) = match req.limit_price {
        Some(limit) => (StopLossOrderKind::Limit, u.price_to_ticks(limit, round)?),
        None => (
            StopLossOrderKind::IOC,
            slippage_cap(trigger, TPSL_MARKET_SLIPPAGE_BPS, closing_buy),
        ),
    };
    let trade_side = if closing_buy {
        PxSide::Bid
    } else {
        PxSide::Ask
    };
    Ok(TriggerOrderParams::new(
        leg_direction(leg, long),
        trade_side,
        kind,
        trigger,
        execution,
    ))
}

pub fn conditional_orders_address(trader: impl Into<Trader>) -> Result<SPubkey> {
    get_conditional_orders_address(&trader.into().pda()).map_err(ix_err)
}

pub fn asset_id(m: &ApiMarket) -> Result<u32> {
    m.asset_id
        .ok_or_else(|| reject("no_asset_id", format!("{} has no asset id", m.symbol)))
}

/// One-time, rent-bearing: must precede the first TP/SL of a trader.
pub fn create_conditional_orders_ix(trader: impl Into<Trader>) -> Result<Instruction> {
    let trader = trader.into();
    let p = CreateConditionalOrdersAccountParams::builder()
        .payer(trader.authority)
        .trader_wallet(trader.authority)
        .trader_account(trader.pda())
        .capacity(CONDITIONAL_ORDERS_CAPACITY)
        .build()
        .map_err(ix_err)?;
    Ok(create_create_conditional_orders_account_ix(p)
        .map_err(ix_err)?
        .into())
}

/// TP/SL on the open position, fired on mark price, reduce-only. `lots` None = all of it.
pub fn position_tpsl_ix(
    m: &ApiMarket,
    keys: &Keys,
    trader: impl Into<Trader>,
    t: TriggerPair,
    lots: Option<u64>,
) -> Result<Instruction> {
    let trader = trader.into();
    let mut b = PlacePositionConditionalOrderParams::builder()
        .payer(trader.authority)
        .trader_account(trader.pda())
        .position_authority(trader.authority)
        .perp_asset_map(keys.perp_asset_map)
        .orderbook(parse_pk(&m.market_pubkey)?)
        .spline_collection(parse_pk(&m.spline_pubkey)?)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .trader_conditional_orders(conditional_orders_address(trader)?)
        .asset_id(asset_id(m)?);
    b = match lots {
        Some(lots) => b.size_base_lots(lots),
        None => b.size_percent(100),
    };
    if let Some(g) = t.greater {
        b = b.greater_trigger_order(g);
    }
    if let Some(l) = t.less {
        b = b.less_trigger_order(l);
    }
    Ok(
        create_place_position_conditional_order_ix(b.build().map_err(ix_err)?)
            .map_err(ix_err)?
            .into(),
    )
}

fn limit_with_tpsl_ix(
    params: &LimitOrderParams,
    trader: Trader,
    t: TriggerPair,
) -> Result<Instruction> {
    let mut b = PlaceLimitOrderWithConditionalsParams::builder()
        .trader_wallet(params.trader())
        .trader_account(params.trader_account())
        .perp_asset_map(params.perp_asset_map())
        .orderbook(params.orderbook())
        .spline_collection(params.spline_collection())
        .global_trader_index(params.global_trader_index().to_vec())
        .active_trader_buffer(params.active_trader_buffer().to_vec())
        .payer(params.trader())
        .trader_conditional_orders(conditional_orders_address(trader)?)
        .order_packet(params.order_packet());
    if let Some(g) = t.greater {
        b = b.greater_trigger_order(g);
    }
    if let Some(l) = t.less {
        b = b.less_trigger_order(l);
    }
    Ok(
        create_place_limit_order_with_conditionals_ix(b.build().map_err(ix_err)?)
            .map_err(ix_err)?
            .into(),
    )
}

/// One active TP/SL leg: its conditional order index and trigger direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveLeg {
    pub index: u8,
    pub direction: Direction,
    /// Closes by buying: it guards a short.
    pub buys: bool,
}

/// Active legs on `asset_id` pointing in one of `directions`. Mirrors the SDK's
/// `ConditionalOrderCollection::active_orders`: the index is the raw slot position and slot 0
/// is reserved ("none" on-chain).
pub fn active_legs(data: &[u8], asset_id: u32, directions: &[Direction]) -> Result<Vec<ActiveLeg>> {
    let orders = ConditionalOrders::try_from_account_bytes(data).map_err(ix_err)?;
    let mut legs = Vec::new();
    for (slot, order) in orders.iter().enumerate().skip(1) {
        let order = order.map_err(ix_err)?;
        if order.asset_id() != asset_id || !order.is_active() {
            continue;
        }
        let index = u8::try_from(slot).map_err(|_| reject("bad_index", slot.to_string()))?;
        for &direction in directions {
            let leg = match direction {
                Direction::GreaterThan => order.greater_trigger_order(),
                Direction::LessThan => order.less_trigger_order(),
            };
            if leg.is_active() {
                legs.push(ActiveLeg {
                    index,
                    direction,
                    buys: leg.flags().is_bid(),
                });
            }
        }
    }
    Ok(legs)
}

/// The take-profit / stop-loss that came with one resting order.
pub struct Attached {
    pub legs: Vec<ActiveLeg>,
    pub pair: TriggerPair,
    /// What the legs can close: the order's fill, as far as the venue has caught up.
    pub fillable: u64,
}

pub fn attached_legs(data: &[u8], asset_id: u32, venue_order_id: &str) -> Result<Option<Attached>> {
    let order_id = parse_venue_order_id(venue_order_id)?;
    let orders = ConditionalOrders::try_from_account_bytes(data).map_err(ix_err)?;
    for (slot, order) in orders.iter().enumerate().skip(1) {
        let order = order.map_err(ix_err)?;
        let parent = order.order_id();
        let parent = (
            parent.price_in_ticks().as_inner(),
            parent.order_sequence_number(),
        );
        if order.asset_id() != asset_id || !order.is_active() || parent != order_id {
            continue;
        }
        let index = u8::try_from(slot).map_err(|_| reject("bad_index", slot.to_string()))?;
        let mut legs = vec![];
        let mut pair = TriggerPair {
            greater: None,
            less: None,
        };
        for (direction, t) in [
            (Direction::GreaterThan, order.greater_trigger_order()),
            (Direction::LessThan, order.less_trigger_order()),
        ] {
            if !t.is_active() {
                continue;
            }
            let buys = t.flags().is_bid();
            legs.push(ActiveLeg {
                index,
                direction,
                buys,
            });
            let again = Some(TriggerOrderParams::new(
                direction,
                if buys { PxSide::Bid } else { PxSide::Ask },
                if t.flags().is_limit_order() {
                    StopLossOrderKind::Limit
                } else {
                    StopLossOrderKind::IOC
                },
                t.trigger_price().as_inner(),
                t.execution_price().as_inner(),
            ));
            match direction {
                Direction::GreaterThan => pair.greater = again,
                Direction::LessThan => pair.less = again,
            }
        }
        return Ok(Some(Attached {
            legs,
            pair,
            fillable: order.fillable_size().as_inner(),
        }));
    }
    Ok(None)
}

/// `executionDirection` for `/v1/ix/cancel-conditional-order` (SDK examples' strings).
pub fn execution_direction(direction: Direction) -> &'static str {
    match direction {
        Direction::GreaterThan => "greater_than",
        Direction::LessThan => "less_than",
    }
}

/// Worst acceptable price in ticks: buy rounds up, sell rounds down (integer math).
pub fn slippage_cap(ref_ticks: u64, bps: u32, buy: bool) -> u64 {
    let r = ref_ticks as u128;
    if buy {
        (r * (10_000 + bps as u128)).div_ceil(10_000) as u64
    } else {
        (r * (10_000u128.saturating_sub(bps as u128)) / 10_000).max(1) as u64
    }
}

/// venue_order_id = "{price_ticks}:{order_sequence_number}" (both needed by CancelOrdersById).
pub fn parse_venue_order_id(id: &str) -> Result<(u64, u64)> {
    let (p, s) = id
        .split_once(':')
        .ok_or_else(|| reject("bad_order_id", id))?;
    Ok((
        p.parse().map_err(|_| reject("bad_order_id", id))?,
        s.parse().map_err(|_| reject("bad_order_id", id))?,
    ))
}

pub fn cancel_ix(
    m: &ApiMarket,
    keys: &Keys,
    trader: impl Into<Trader>,
    venue_order_ids: &[String],
) -> Result<Instruction> {
    let trader = trader.into();
    let ids = venue_order_ids
        .iter()
        .map(|id| parse_venue_order_id(id).map(|(ticks, seq)| CancelId::new(ticks, seq)))
        .collect::<Result<_>>()?;
    let p = CancelOrdersByIdParams::builder()
        .trader(trader.authority)
        .trader_account(trader.pda())
        .perp_asset_map(keys.perp_asset_map)
        .orderbook(parse_pk(&m.market_pubkey)?)
        .spline_collection(parse_pk(&m.spline_pubkey)?)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .order_ids(ids)
        .build()
        .map_err(ix_err)?;
    Ok(create_cancel_orders_by_id_ix(p).map_err(ix_err)?.into())
}

// ---------- collateral builders (one tx each, signed by the authority) ----------

/// USDC -> Ember wrap -> DepositFunds. `micro` = integer micro-USDC.
pub fn deposit_usdc_ixs(keys: &Keys, authority: SPubkey, micro: u64) -> Result<Vec<Instruction>> {
    let usdc_ata = get_associated_token_address(&authority, &usdc_mint()).map_err(ix_err)?;
    let px_ata = get_associated_token_address(&authority, &keys.canonical_mint).map_err(ix_err)?;
    let ata =
        create_associated_token_account_idempotent_ix(authority, authority, keys.canonical_mint)
            .map_err(ix_err)?;
    let ember = EmberDepositParams::builder()
        .trader(authority)
        .usdc_mint(usdc_mint())
        .canonical_mint(keys.canonical_mint)
        .trader_usdc_account(usdc_ata)
        .trader_phoenix_account(px_ata)
        .amount(micro)
        .build()
        .map_err(ix_err)?;
    let dep = DepositFundsParams::builder()
        .trader(authority)
        .trader_account(trader_pda(&authority))
        .canonical_mint(keys.canonical_mint)
        .global_vault(keys.global_vault)
        .trader_token_account(px_ata)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .amount(micro)
        .build()
        .map_err(ix_err)?;
    Ok(vec![
        ata.into(),
        create_ember_deposit_ix(ember).map_err(ix_err)?.into(),
        create_deposit_funds_ix(dep).map_err(ix_err)?.into(),
    ])
}

/// Immediate withdraw: WithdrawFunds -> Ember unwrap to USDC (0.50 USDC venue fee).
/// Fails if the global withdraw queue is active; queued withdrawals are not built here.
pub fn withdraw_usdc_ixs(keys: &Keys, authority: SPubkey, micro: u64) -> Result<Vec<Instruction>> {
    let usdc_ata = get_associated_token_address(&authority, &usdc_mint()).map_err(ix_err)?;
    let px_ata = get_associated_token_address(&authority, &keys.canonical_mint).map_err(ix_err)?;
    let px_ata_ix =
        create_associated_token_account_idempotent_ix(authority, authority, keys.canonical_mint)
            .map_err(ix_err)?;
    let approve = SplApproveParams::builder()
        .source(px_ata)
        .delegate(get_ember_state_address().map_err(ix_err)?)
        .owner(authority)
        .amount(micro)
        .build()
        .map_err(ix_err)?;
    let usdc_ata_ix =
        create_associated_token_account_idempotent_ix(authority, authority, usdc_mint())
            .map_err(ix_err)?;
    let wd = WithdrawFundsParams::builder()
        .trader(authority)
        .trader_account(trader_pda(&authority))
        .perp_asset_map(keys.perp_asset_map)
        .global_vault(keys.global_vault)
        .trader_token_account(px_ata)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .withdraw_queue(keys.withdraw_queue)
        .amount(micro)
        .build()
        .map_err(ix_err)?;
    let ember = EmberWithdrawParams::builder()
        .trader(authority)
        .usdc_mint(usdc_mint())
        .canonical_mint(keys.canonical_mint)
        .trader_usdc_account(usdc_ata)
        .trader_phoenix_account(px_ata)
        .amount(Some(micro))
        .build()
        .map_err(ix_err)?;
    Ok(vec![
        px_ata_ix.into(),
        create_spl_approve_ix(approve).map_err(ix_err)?.into(),
        usdc_ata_ix.into(),
        create_withdraw_funds_ix(wd).map_err(ix_err)?.into(),
        create_ember_withdraw_ix(ember).map_err(ix_err)?.into(),
    ])
}

/// Native SOL collateral (80% weight): realloc -> transfer lamports -> sync.
pub fn deposit_sol_ixs(keys: &Keys, authority: SPubkey, lamports: u64) -> Result<Vec<Instruction>> {
    let sync = SyncNativeParams::builder()
        .trader_account(trader_pda(&authority))
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .build()
        .map_err(ix_err)?;
    Ok(
        create_deposit_native_sol_ixs(authority, authority, lamports, sync)
            .map_err(ix_err)?
            .into_iter()
            .map(Into::into)
            .collect(),
    )
}

pub fn withdraw_sol_ixs(
    keys: &Keys,
    authority: SPubkey,
    lamports: u64,
) -> Result<Vec<Instruction>> {
    let p = WithdrawNativeSolParams::builder()
        .trader(authority)
        .trader_account(trader_pda(&authority))
        .perp_asset_map(keys.perp_asset_map)
        .destination(authority)
        .withdraw_queue(keys.withdraw_queue)
        .global_trader_index(keys.global_trader_index.clone())
        .active_trader_buffer(keys.active_trader_buffer.clone())
        .action(WithdrawNativeSolAction::WithoutExcess { amount: lamports })
        .build()
        .map_err(ix_err)?;
    Ok(vec![
        create_withdraw_native_sol_ix(p).map_err(ix_err)?.into(),
    ])
}

/// Collateral ixs for `asset` ("USDC" | "SOL") plus lamports leaving the wallet as the amount.
pub fn funds_ixs(
    keys: &Keys,
    authority: SPubkey,
    deposit: bool,
    asset: &str,
    amount: Decimal,
) -> Result<(Vec<Instruction>, u64)> {
    match (asset, deposit) {
        ("USDC", true) => Ok((
            deposit_usdc_ixs(keys, authority, usdc_to_micro(amount)?)?,
            0,
        )),
        ("USDC", false) => Ok((
            withdraw_usdc_ixs(keys, authority, usdc_to_micro(amount)?)?,
            0,
        )),
        ("SOL", true) => {
            let l = sol_to_lamports(amount)?;
            Ok((deposit_sol_ixs(keys, authority, l)?, l))
        }
        ("SOL", false) => Ok((
            withdraw_sol_ixs(keys, authority, sol_to_lamports(amount)?)?,
            0,
        )),
        _ => Err(reject("unsupported_asset", asset)),
    }
}

// ---------- register (no-referral path) ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiIx {
    pub program_id: String,
    pub keys: Vec<ApiMeta>,
    pub data: Vec<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiMeta {
    pub pubkey: String,
    pub is_signer: bool,
    pub is_writable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRegisterResp {
    pub instructions: Vec<ApiIx>,
    pub trader_pda: String,
    pub trader_onboarder: String,
}

pub fn api_ix(i: &ApiIx) -> Result<Instruction> {
    Ok(Instruction {
        program_id: parse_pk(&i.program_id)?,
        accounts: i
            .keys
            .iter()
            .map(|k| {
                Ok(AccountMeta {
                    pubkey: parse_pk(&k.pubkey)?,
                    is_signer: k.is_signer,
                    is_writable: k.is_writable,
                })
            })
            .collect::<Result<_>>()?,
        data: i.data.clone(),
    })
}

/// Most a register tx may take from the user (rent + fees measured 0.0279 SOL, 2026-12-08).
pub const MAX_REGISTER_LAMPORTS: u64 = 100_000_000;
const COMPUTE_BUDGET_ID: &str = "ComputeBudget111111111111111111111111111111";

/// Phoenix's API builds the register ixs and we sign them, so check them first: only Phoenix,
/// System CreateAccount (Phoenix-owned, bounded rent) and Compute Budget; signers exactly
/// {authority (payer), onboarder}.
pub fn verify_register(m: &v0::Message, authority: &SPubkey, onboarder: &SPubkey) -> Result<()> {
    let bad = |why: String| Err(reject("register_unsafe", why));
    if !m.address_table_lookups.is_empty() {
        return bad("address lookup tables".into());
    }
    let n = m.header.num_required_signatures as usize;
    let signers = &m.account_keys[..n.min(m.account_keys.len())];
    if signers.first() != Some(authority) || signers.len() != 2 || signers[1] != *onboarder {
        return bad(format!("unexpected signers {signers:?}"));
    }
    let budget = parse_pk(COMPUTE_BUDGET_ID)?;
    let system = SPubkey::default();
    for ix in &m.instructions {
        let Some(prog) = m.account_keys.get(ix.program_id_index as usize) else {
            return bad("bad program index".into());
        };
        if prog == &*PHOENIX_PROGRAM_ID || *prog == budget {
            continue;
        }
        if *prog != system {
            return bad(format!("program {prog} not allowed"));
        }
        // CreateAccount = [0u32 LE][lamports u64][space u64][owner 32].
        let d = &ix.data;
        if d.len() != 52 || d[..4] != [0, 0, 0, 0] {
            return bad("system ix other than CreateAccount".into());
        }
        let lamports = u64::from_le_bytes(d[4..12].try_into().expect("len checked"));
        if d[20..52] != PHOENIX_PROGRAM_ID.to_bytes() || lamports > MAX_REGISTER_LAMPORTS {
            return bad(format!(
                "CreateAccount owner/lamports out of bounds ({lamports})"
            ));
        }
    }
    Ok(())
}

// ---------- tx assembly ----------

pub fn compile(payer: &SPubkey, ixs: &[Instruction], blockhash: Hash) -> Result<v0::Message> {
    v0::Message::try_compile(payer, ixs, &[], blockhash)
        .map_err(|e| reject("compile", e.to_string()))
}

pub fn message_bytes(m: &v0::Message) -> Vec<u8> {
    VersionedMessage::V0(m.clone()).serialize()
}

fn short_vec(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

/// Wire format: shortvec(#sigs) ‖ sigs ‖ message.
pub fn wire(sigs: &[[u8; 64]], msg: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + sigs.len() * 64 + msg.len());
    short_vec(sigs.len(), &mut out);
    for s in sigs {
        out.extend_from_slice(s);
    }
    out.extend_from_slice(msg);
    out
}

/// Sign with `signer` at its slot; other signer slots stay zero (filled by e.g. Phoenix onboarder).
pub async fn sign_message(
    m: &v0::Message,
    signer: &dyn Signer,
    purpose: SignPurpose,
) -> Result<(Vec<u8>, String)> {
    let me = spk(&signer.pubkey());
    let n = m.header.num_required_signatures as usize;
    let idx = m.account_keys[..n]
        .iter()
        .position(|k| *k == me)
        .ok_or_else(|| Error::Signer("wallet is not a signer of this tx".into()))?;
    let bytes = message_bytes(m);
    let sig = signer.sign(&bytes, purpose).await?;
    let mut sigs = vec![[0u8; 64]; n];
    sigs[idx] = sig.0;
    Ok((wire(&sigs, &bytes), bs58::encode(sig.0).into_string()))
}

pub fn with_budget(cu: u32, micro_lamports: u64, ixs: &[Instruction]) -> Vec<Instruction> {
    let mut v = vec![
        ComputeBudgetInstruction::set_compute_unit_limit(cu),
        ComputeBudgetInstruction::set_compute_unit_price(micro_lamports),
    ];
    v.extend_from_slice(ixs);
    v
}

/// Simulated units ×1.2, capped at 1.4M.
pub fn cu_limit(units: u64) -> u32 {
    ((units as f64 * 1.2).ceil() as u64).clamp(10_000, MAX_CU as u64) as u32
}

pub fn writable_accounts(ixs: &[Instruction]) -> Vec<String> {
    let mut v: Vec<String> = ixs
        .iter()
        .flat_map(|i| {
            i.accounts
                .iter()
                .filter(|a| a.is_writable && !a.is_signer)
                .map(|a| a.pubkey.to_string())
        })
        .collect();
    v.sort();
    v.dedup();
    v.truncate(128);
    v
}

// ---------- errors ----------

/// `meta.err` / simulation err -> `Error::Rejected` with the venue's numeric code where present.
fn sim_logs(v: &Value) -> Vec<String> {
    v["logs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|l| l.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Program log when the trader PDA doesn't exist yet (seen live 2026-12-08, DepositFunds/ReallocTrader).
const UNREGISTERED_TRADER_LOG: &str = "DynamicTrader header is too small";

/// Failed simulation -> typed error. The program reports a never-activated wallet only as
/// InvalidAccountData, so the logs decide NotOnboarded.
pub fn map_sim_error(err: &Value, logs: &[String], ixs: &[Instruction]) -> Error {
    tracing::warn!(?logs, "phoenix simulation failed");
    if logs.iter().any(|l| l.contains(UNREGISTERED_TRADER_LOG)) {
        return Error::NotOnboarded;
    }
    if let Some((have, need)) = logs.iter().find_map(|l| insufficient_lamports(l)) {
        return Error::Rejected {
            code: INSUFFICIENT_SOL.into(),
            message: format!(
                "Not enough SOL: needs {} SOL, wallet has {} SOL. Add at least {} SOL (plus a little for network fees) and try again.",
                sol(need),
                sol(have),
                sol(need.saturating_sub(have)),
            ),
        };
    }
    map_tx_error(err, ixs)
}

/// `Error::Rejected` code when the wallet can't cover rent/fees/transfer.
pub const INSUFFICIENT_SOL: &str = "insufficient_sol";

/// System program log: "Transfer: insufficient lamports 26730684, need 27879040" -> (have, need).
fn insufficient_lamports(log: &str) -> Option<(u64, u64)> {
    let rest = log.split("insufficient lamports ").nth(1)?;
    let (have, need) = rest.split_once(", need ")?;
    Some((have.trim().parse().ok()?, need.trim().parse().ok()?))
}

/// Lamports -> SOL text, rounded up to 4 decimals so "add X" is never short.
fn sol(lamports: u64) -> String {
    let tenth_milli = lamports.div_ceil(100_000);
    format!("{}.{:04}", tenth_milli / 10_000, tenth_milli % 10_000)
}

pub fn map_tx_error(err: &Value, ixs: &[Instruction]) -> Error {
    if let Some([idx, inner]) = err
        .get("InstructionError")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        && let (Some(idx), Some(code)) =
            (idx.as_u64(), inner.get("Custom").and_then(|c| c.as_u64()))
    {
        let program = ixs.get(idx as usize).map(|i| i.program_id);
        let info = program.and_then(|p| decode_program_error(&p, code as u32));
        return Error::Rejected {
            code: code.to_string(),
            message: info.map_or_else(
                || format!("custom program error {code}"),
                |i| format!("{}: {}", i.name, i.message),
            ),
        };
    }
    let code = match err {
        Value::String(s) => s.clone(),
        Value::Object(o) => o
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "tx_error".into()),
        _ => "tx_error".into(),
    };
    Error::Rejected {
        code,
        message: err.to_string(),
    }
}

// ---------- RPC ----------

pub struct Rpc {
    client: reqwest::Client,
    url: RwLock<String>,
}

impl Rpc {
    pub fn new(url: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .expect("reqwest"),
            url: RwLock::new(url.to_string()),
        }
    }

    pub fn set_url(&self, url: &str) {
        *self.url.write().unwrap_or_else(|e| e.into_inner()) = url.to_string();
    }

    /// JSON-RPC errors come back as `Rejected { code: "rpc:<code>" }`.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let url = self.url.read().unwrap_or_else(|e| e.into_inner()).clone();
        let resp = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(net_err)?;
        let status = resp.status().as_u16();
        if status == 429 {
            return Err(Error::RateLimited {
                retry_after_ms: 1000,
            });
        }
        let v: Value = resp.json().await.map_err(net_err)?;
        if let Some(e) = v.get("error") {
            return Err(Error::Rejected {
                code: format!(
                    "rpc:{}",
                    e.get("code").and_then(|c| c.as_i64()).unwrap_or(0)
                ),
                message: e
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
        if !(200..300).contains(&status) {
            return Err(Error::Http {
                status,
                body: v.to_string(),
            });
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }

    pub async fn latest_blockhash(&self) -> Result<(Hash, u64)> {
        let r = self
            .call("getLatestBlockhash", json!([{"commitment": "confirmed"}]))
            .await?;
        let v = &r["value"];
        let h = v["blockhash"]
            .as_str()
            .ok_or_else(|| Error::Decode("blockhash".into()))?;
        let h = Hash::from_str(h).map_err(|e| Error::Decode(e.to_string()))?;
        let lv = v["lastValidBlockHeight"]
            .as_u64()
            .ok_or_else(|| Error::Decode("lastValidBlockHeight".into()))?;
        Ok((h, lv))
    }

    pub async fn slot(&self) -> Result<u64> {
        self.call("getSlot", json!([{"commitment": "confirmed"}]))
            .await?
            .as_u64()
            .ok_or_else(|| Error::Decode("slot".into()))
    }

    pub async fn block_height(&self) -> Result<u64> {
        self.call("getBlockHeight", json!([{"commitment": "confirmed"}]))
            .await?
            .as_u64()
            .ok_or_else(|| Error::Decode("block height".into()))
    }

    /// Opens (or keeps open) the connections an order uses at once, so it waits for no handshake.
    pub(crate) async fn warm(&self) {
        let ping = || self.call("getHealth", json!([]));
        let _ = tokio::join!(ping(), ping(), ping());
    }

    /// µlamports/CU: Helius `getPriorityFeeEstimate`, else that percentile of
    /// `getRecentPrioritizationFees`; then floor + cap.
    pub async fn priority_fee(&self, accounts: &[String], priority: crate::Priority) -> u64 {
        let (level, percentile) = priority.level();
        let helius = self
            .call(
                "getPriorityFeeEstimate",
                json!([{"accountKeys": accounts, "options": {"priorityLevel": level}}]),
            )
            .await
            .ok()
            .and_then(|r| parse_helius_fee(&r));
        let fee = match helius {
            Some(f) => f,
            None => self
                .call("getRecentPrioritizationFees", json!([accounts]))
                .await
                .ok()
                .map(|r| percentile_fee(&r, percentile))
                .unwrap_or(MIN_PRIORITY_FEE),
        };
        clamp_fee(fee, priority.cap())
    }

    /// Raw account bytes; `None` if the account doesn't exist.
    pub async fn account_data(&self, addr: &SPubkey) -> Result<Option<Vec<u8>>> {
        let r = self
            .call(
                "getAccountInfo",
                json!([addr.to_string(), {"encoding": "base64", "commitment": "confirmed"}]),
            )
            .await?;
        let v = &r["value"];
        if v.is_null() {
            return Ok(None);
        }
        let b64 = v["data"][0]
            .as_str()
            .ok_or_else(|| Error::Decode("account data".into()))?;
        B64.decode(b64)
            .map(Some)
            .map_err(|e| Error::Decode(format!("account data: {e}")))
    }

    /// Returns (err, unitsConsumed). Unsigned tx is fine: sigVerify off, blockhash replaced.
    pub async fn balance(&self, addr: &SPubkey) -> Result<u64> {
        self.call(
            "getBalance",
            json!([addr.to_string(), {"commitment": "confirmed"}]),
        )
        .await?["value"]
            .as_u64()
            .ok_or_else(|| Error::Decode("balance".into()))
    }

    /// Simulate and return `addr`'s lamports after the tx (None if the simulation failed) + logs.
    pub async fn simulate_lamports_after(
        &self,
        tx: &[u8],
        addr: &SPubkey,
    ) -> Result<(Option<Value>, Option<u64>, Vec<String>)> {
        let r = self
            .call(
                "simulateTransaction",
                json!([B64.encode(tx), {"encoding": "base64", "sigVerify": false, "replaceRecentBlockhash": true,
                    "commitment": "confirmed", "accounts": {"encoding": "base64", "addresses": [addr.to_string()]}}]),
            )
            .await?;
        let v = &r["value"];
        let err = v.get("err").filter(|e| !e.is_null()).cloned();
        Ok((err, v["accounts"][0]["lamports"].as_u64(), sim_logs(v)))
    }

    pub async fn simulate(&self, tx: &[u8]) -> Result<(Option<Value>, Option<u64>, Vec<String>)> {
        let r = self
            .call(
                "simulateTransaction",
                json!([B64.encode(tx), {"encoding": "base64", "sigVerify": false, "replaceRecentBlockhash": true, "commitment": "confirmed"}]),
            )
            .await?;
        let v = &r["value"];
        let err = v.get("err").filter(|e| !e.is_null()).cloned();
        Ok((err, v["unitsConsumed"].as_u64(), sim_logs(v)))
    }

    pub async fn send(&self, tx: &[u8]) -> Result<String> {
        let r = self
            .call("sendTransaction", json!([B64.encode(tx), {"encoding": "base64", "skipPreflight": true, "maxRetries": 0}]))
            .await?;
        r.as_str()
            .map(String::from)
            .ok_or_else(|| Error::Decode("signature".into()))
    }

    /// None = not seen. Some(err) where err is Null on success.
    pub async fn status(&self, sig: &str) -> Result<Option<(Value, String)>> {
        let r = self
            .call(
                "getSignatureStatuses",
                json!([[sig], {"searchTransactionHistory": true}]),
            )
            .await?;
        let s = &r["value"][0];
        if s.is_null() {
            return Ok(None);
        }
        let conf = s["confirmationStatus"]
            .as_str()
            .unwrap_or("processed")
            .to_string();
        Ok(Some((s.get("err").cloned().unwrap_or(Value::Null), conf)))
    }

    /// Newest first.
    pub async fn signatures_for(&self, address: &SPubkey, limit: usize) -> Result<Vec<String>> {
        let r = self
            .call(
                "getSignaturesForAddress",
                json!([address.to_string(), {"limit": limit, "commitment": "confirmed"}]),
            )
            .await?;
        Ok(r.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["signature"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn transaction(&self, sig: &str) -> Result<Value> {
        self.call("getTransaction", json!([sig, {"encoding": "json", "maxSupportedTransactionVersion": 0, "commitment": "confirmed"}]))
            .await
    }
}

pub fn parse_helius_fee(r: &Value) -> Option<u64> {
    r.get("priorityFeeEstimate")
        .and_then(|f| f.as_f64())
        .filter(|f| f.is_finite() && *f >= 0.0)
        .map(|f| f.ceil() as u64)
}

pub fn percentile_fee(r: &Value, pct: usize) -> u64 {
    let mut fees: Vec<u64> = r
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["prioritizationFee"].as_u64())
                .collect()
        })
        .unwrap_or_default();
    if fees.is_empty() {
        return MIN_PRIORITY_FEE;
    }
    fees.sort_unstable();
    fees[((fees.len() - 1) * pct).div_ceil(100)]
}

/// Floor at MIN_PRIORITY_FEE unless the user's cap is lower; the cap always wins.
pub fn clamp_fee(fee: u64, cap: u64) -> u64 {
    fee.clamp(MIN_PRIORITY_FEE.min(cap), cap)
}

/// Outcome of a confirm loop.
#[derive(Debug, PartialEq)]
pub enum Landed {
    Ok,
    Failed(Value),
    /// Blockhash expired without the tx landing: it can never execute.
    Expired,
}

/// Rebroadcast the same signed tx every ~2 s until confirmed, expired, or `timeout` (-> Unknown).
pub async fn send_and_confirm(
    rpc: &Rpc,
    tx: &[u8],
    sig: &str,
    last_valid: u64,
    timeout: Duration,
) -> Result<Landed> {
    confirm(rpc, Some(tx), sig, last_valid, timeout).await
}

/// Poll only: someone else (Phoenix's register endpoint) submitted the tx.
pub async fn confirm_only(
    rpc: &Rpc,
    sig: &str,
    last_valid: u64,
    timeout: Duration,
) -> Result<Landed> {
    confirm(rpc, None, sig, last_valid, timeout).await
}

async fn confirm(
    rpc: &Rpc,
    tx: Option<&[u8]>,
    sig: &str,
    last_valid: u64,
    timeout: Duration,
) -> Result<Landed> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut last_round = None::<tokio::time::Instant>;
    loop {
        let is_round = last_round.is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
        if is_round {
            if let Some(tx) = tx
                && let Err(e) = rpc.send(tx).await
            {
                tracing::debug!(%e, "phoenix send attempt failed");
            }
            last_round = Some(tokio::time::Instant::now());
        }
        // about one Solana slot
        tokio::time::sleep(Duration::from_millis(400)).await;
        match rpc.status(sig).await {
            Ok(Some((err, conf))) if conf != "processed" => {
                return Ok(if err.is_null() {
                    Landed::Ok
                } else {
                    Landed::Failed(err)
                });
            }
            Ok(_) => {}
            Err(e) => tracing::debug!(%e, "phoenix status poll failed"),
        }
        if is_round
            && let Ok(h) = rpc.block_height().await
            && h > last_valid
        {
            return after_expiry(rpc, sig).await;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::Unknown(format!(
                "{sig}: not confirmed in {timeout:?}"
            )));
        }
    }
}

const EXPIRY_POLLS: usize = 3;

/// Block height passed `last_valid`. Load-balanced RPC nodes can lag, so look several times
/// before declaring the tx dead.
pub async fn after_expiry(rpc: &Rpc, sig: &str) -> Result<Landed> {
    let mut polls = Vec::with_capacity(EXPIRY_POLLS);
    for i in 0..EXPIRY_POLLS {
        if i > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let p = rpc.status(sig).await;
        let landed = matches!(&p, Ok(Some((_, c))) if c != "processed");
        polls.push(p);
        if landed {
            break;
        }
    }
    expiry_verdict(sig, polls)
}

/// Any confirmed sighting wins; all clean "not found" = Expired; anything else = Unknown.
pub fn expiry_verdict(sig: &str, polls: Vec<Result<Option<(Value, String)>>>) -> Result<Landed> {
    let mut ambiguous = None;
    for p in polls {
        match p {
            Ok(Some((err, conf))) if conf != "processed" => {
                return Ok(if err.is_null() {
                    Landed::Ok
                } else {
                    Landed::Failed(err)
                });
            }
            Ok(Some(_)) => ambiguous = Some("seen at processed only".to_string()),
            Ok(None) => {}
            Err(e) => ambiguous = Some(e.to_string()),
        }
    }
    match ambiguous {
        None => Ok(Landed::Expired),
        Some(why) => Err(Error::Unknown(format!("{sig}: after expiry, {why}"))),
    }
}

// ---------- reconcile by client order id ----------

/// Account keys of a `getTransaction` (json) result, static then loaded.
pub fn tx_account_keys(tx: &Value) -> Vec<String> {
    let mut v: Vec<String> = tx["transaction"]["message"]["accountKeys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str().map(String::from))
        .collect();
    for part in ["writable", "readonly"] {
        v.extend(
            tx["meta"]["loadedAddresses"][part]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(String::from)),
        );
    }
    v
}

/// True if a top-level Phoenix instruction in `tx` carries `coid` (LE u128 in the order packet).
pub fn tx_has_client_order_id(tx: &Value, coid: u128) -> bool {
    let keys = tx_account_keys(tx);
    let needle = coid.to_le_bytes();
    let px = PHOENIX_PROGRAM_ID.to_string();
    tx["transaction"]["message"]["instructions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|ix| {
            let is_px = ix["programIdIndex"]
                .as_u64()
                .and_then(|i| keys.get(i as usize))
                .is_some_and(|k| *k == px);
            is_px
                && bs58::decode(ix["data"].as_str().unwrap_or(""))
                    .into_vec()
                    .is_ok_and(|d| d.windows(16).any(|w| w == needle))
        })
}

// ---------- fill parsing ----------

#[derive(Debug, Default, PartialEq)]
pub struct Fills {
    pub base_lots: u64,
    pub quote_lots: u64,
    /// (price_ticks, order_sequence_number, resting lots) if the order rested.
    pub placed: Option<(u64, u64, i64)>,
    pub rejected: Option<String>,
}

/// Decode Phoenix log events from a `getTransaction` (json encoding) result.
pub fn parse_fills(tx: &Value, coid: u128) -> Result<Fills> {
    let msg = &tx["transaction"]["message"];
    let meta = &tx["meta"];
    let mut keys: Vec<SPubkey> = Vec::new();
    for k in msg["accountKeys"].as_array().into_iter().flatten() {
        keys.push(parse_pk(k.as_str().unwrap_or(""))?);
    }
    for part in ["writable", "readonly"] {
        for k in meta["loadedAddresses"][part]
            .as_array()
            .into_iter()
            .flatten()
        {
            keys.push(parse_pk(k.as_str().unwrap_or(""))?);
        }
    }
    let decode = |ix: &Value| -> Result<(SPubkey, Vec<u8>)> {
        let pi = ix["programIdIndex"]
            .as_u64()
            .ok_or_else(|| Error::Decode("programIdIndex".into()))? as usize;
        let pid = *keys
            .get(pi)
            .ok_or_else(|| Error::Decode("program index out of range".into()))?;
        let data = bs58::decode(ix["data"].as_str().unwrap_or(""))
            .into_vec()
            .map_err(|e| Error::Decode(e.to_string()))?;
        Ok((pid, data))
    };
    let top: Vec<(SPubkey, Vec<u8>)> = msg["instructions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(decode)
        .collect::<Result<_>>()?;
    type InnerIx = (SPubkey, Vec<u8>, Option<u32>);
    let mut inner: Vec<(u8, Vec<InnerIx>)> = Vec::new();
    for g in meta["innerInstructions"].as_array().into_iter().flatten() {
        let idx = g["index"].as_u64().unwrap_or(0) as u8;
        let mut v = Vec::new();
        for ix in g["instructions"].as_array().into_iter().flatten() {
            let (p, d) = decode(ix)?;
            v.push((p, d, ix["stackHeight"].as_u64().map(|h| h as u32)));
        }
        inner.push((idx, v));
    }
    let top_views: Vec<RpcInstructionView> = top
        .iter()
        .map(|(p, d)| RpcInstructionView {
            program_id: p.as_ref(),
            data: d,
        })
        .collect();
    let inner_views: Vec<Vec<RpcInnerInstructionView>> = inner
        .iter()
        .map(|(_, v)| {
            v.iter()
                .map(|(p, d, h)| RpcInnerInstructionView {
                    program_id: p.as_ref(),
                    data: d,
                    stack_height: *h,
                })
                .collect()
        })
        .collect();
    let groups: Vec<RpcInnerInstructionGroup> = inner
        .iter()
        .zip(&inner_views)
        .map(|((idx, _), v)| RpcInnerInstructionGroup {
            index: *idx,
            instructions: v,
        })
        .collect();
    let parsed =
        parse_events_from_rpc_instructions(&top_views, &groups, PHOENIX_PROGRAM_ID.as_ref());

    // orders sharing a tx: a trade event names no order, but its instruction carries the id
    let needle = coid.to_le_bytes();
    let is_ours = |ins: &ParsedInstructionEvents| {
        let ix = ins.stack_path.first().and_then(|i| top.get(*i as usize));
        coid == 0 || ix.is_some_and(|(_, d)| d.windows(16).any(|w| w == needle))
    };
    let coid_bytes = phoenix_rise::ix::prelude::client_order_id_to_bytes(coid);
    let mut f = Fills::default();
    for ins in parsed.iter().filter(|i| is_ours(i)) {
        for ev in &ins.events {
            match ev {
                MarketEvent::TradeSummary(t) => {
                    f.base_lots += t.base_lots_filled.as_inner();
                    f.quote_lots += t.quote_lots_filled.as_inner();
                }
                MarketEvent::OrderPlaced(p) if p.client_order_id == coid_bytes || coid == 0 => {
                    f.placed = Some((
                        p.price.as_inner(),
                        p.order_sequence_number,
                        p.quantity.as_inner(),
                    ));
                }
                MarketEvent::OrderRejected(r) if r.client_order_id == coid_bytes || coid == 0 => {
                    f.rejected = Some(r.reason_str());
                }
                _ => {}
            }
        }
    }
    Ok(f)
}

pub fn fills_to_result(
    f: &Fills,
    u: &Units,
    requested_lots: u64,
    client_id: &str,
    sig: &str,
) -> OrderResult {
    let filled = u.lots_to_size(f.base_lots as i128);
    let avg = (f.base_lots > 0)
        .then(|| (Decimal::from(f.quote_lots) / Decimal::from(1_000_000u32) / filled).to_f64())
        .flatten();
    let status = if f.rejected.is_some() && f.base_lots == 0 {
        OrderStatus::Rejected
    } else if f.placed.is_some() {
        if f.base_lots > 0 {
            OrderStatus::PartiallyFilled
        } else {
            OrderStatus::Open
        }
    } else if f.base_lots >= requested_lots && requested_lots > 0 {
        OrderStatus::Filled
    } else if f.base_lots > 0 {
        OrderStatus::PartiallyFilled
    } else {
        OrderStatus::Cancelled
    };
    OrderResult {
        client_id: client_id.to_string(),
        venue_order_id: f.placed.map(|(p, s, _)| format!("{p}:{s}")),
        status,
        filled_size: filled.to_f64().unwrap_or(0.0),
        avg_price: avg,
        tx_signature: Some(sig.to_string()),
        message: f.rejected.clone(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rest::LeverageTier;
    use desk_model::{Pubkey, Signature};
    use ed25519_dalek::{Signer as _, SigningKey};

    pub struct FakeSigner(pub SigningKey);

    impl FakeSigner {
        pub fn new() -> Self {
            Self(SigningKey::from_bytes(&[7u8; 32]))
        }
    }

    #[async_trait::async_trait]
    impl Signer for FakeSigner {
        fn pubkey(&self) -> Pubkey {
            Pubkey(self.0.verifying_key().to_bytes())
        }
        async fn sign(&self, message: &[u8], _: SignPurpose) -> Result<Signature> {
            Ok(Signature(self.0.sign(message).to_bytes()))
        }
    }

    pub fn sol_market() -> ApiMarket {
        ApiMarket {
            symbol: "SOL".into(),
            market_status: "active".into(),
            market_pubkey: "71Si24E4uc3oCaPbPZTozC1ptSNNqygjjebxSmErSsC2".into(),
            spline_pubkey: "EVhkquLbfm5rDRXtZu9FoyDSXX5mYq2EYU6yD8zfKEqM".into(),
            tick_size: 100,
            base_lots_decimals: 2,
            leverage_tiers: vec![LeverageTier { max_leverage: 25.0 }],
            isolated_only: false,
            asset_id: Some(0),
            taker_fee: Some(0.00035),
            maker_fee: None,
            risk_factors: None,
            funding_interval_seconds: Some(3600),
            stats_snapshot: None,
            metadata: None,
        }
    }

    pub fn keys() -> Keys {
        Keys::parse(
            &serde_json::from_str(r#"{"canonicalMint":"PhUsd11YkbjSaWjFncfAAmatntsjx3MgDR9B6g1ks3A","globalVault":"csZXgw2G58hbiWc9ndxaxrQVYVvqdXgQzYLuznEzHJu","perpAssetMap":"2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC","globalTraderIndex":["HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK"],"activeTraderBuffer":["2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok"],"withdrawQueue":"3c3NTwpg7yW91FxijkHBXwVH1xUifun3Z8TC5eW5Si3K"}"#).unwrap(),
        )
        .unwrap()
    }

    fn req(kind: OrderKind, side: OrderSide, size: &str, reduce_only: bool) -> OrderRequest {
        OrderRequest {
            client_id: "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6b".into(),
            symbol: "SOL".into(),
            side,
            outcome: None,
            kind,
            size: Size::Base(Decimal::from_str(size).unwrap()),
            reduce_only,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        }
    }

    fn leg(trigger: &str, limit: Option<&str>) -> TpSl {
        TpSl {
            trigger_price: Decimal::from_str(trigger).unwrap(),
            limit_price: limit.map(|l| Decimal::from_str(l).unwrap()),
        }
    }

    fn auth() -> SPubkey {
        parse_pk("HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK").unwrap()
    }

    #[test]
    fn tpsl_legs_fire_the_right_way_for_each_side() {
        let u = sol_market().units();
        let (tp, sl) = (leg("70", None), leg("50", Some("49.99")));
        let long = trigger_pair(Some(&tp), Some(&sl), true, &u)
            .unwrap()
            .unwrap();
        let g = long.greater.unwrap();
        let l = long.less.unwrap();
        // Long closes by selling: TP above (greater), SL below (less).
        assert_eq!(g.trigger_direction(), Direction::GreaterThan);
        assert_eq!(g.trade_side(), PxSide::Ask);
        assert_eq!(g.order_kind(), StopLossOrderKind::IOC);
        assert_eq!(g.trigger_price(), 7_000);
        assert_eq!(g.execution_price(), 6_300); // 10% under trigger
        assert_eq!(l.order_kind(), StopLossOrderKind::Limit);
        assert_eq!((l.trigger_price(), l.execution_price()), (5_000, 4_999));

        let short = trigger_pair(Some(&tp), None, false, &u).unwrap().unwrap();
        let s = short.less.unwrap();
        assert!(short.greater.is_none());
        assert_eq!(s.trade_side(), PxSide::Bid);
        assert_eq!(s.execution_price(), 7_700);
        assert!(trigger_pair(None, None, true, &u).unwrap().is_none());
    }

    #[test]
    fn conditional_ids_round_trip() {
        for d in [Direction::GreaterThan, Direction::LessThan] {
            let id = conditional_order_id(d);
            assert_eq!(parse_conditional_order_id(&id).unwrap(), Some(d));
        }
        assert_eq!(parse_conditional_order_id("6100:7").unwrap(), None);
        assert!(parse_conditional_order_id("cond:up").is_err());
        assert_eq!(leg_direction(Leg::StopLoss, false), Direction::GreaterThan);
    }

    #[test]
    fn market_order_with_tpsl_adds_position_conditional() {
        let mut r = req(
            OrderKind::Market { slippage_bps: None },
            OrderSide::Buy,
            "1",
            false,
        );
        r.take_profit = Some(leg("70", None));
        let p = order_ix(&r, &sol_market(), &keys(), auth(), Some(6_100), Some(9)).unwrap();
        let then = p.then.expect("position conditional");
        assert_eq!(then.program_id, *PHOENIX_PROGRAM_ID);
        assert_eq!(then.accounts.len(), 13);
        let cond = conditional_orders_address(auth()).unwrap();
        assert!(
            then.accounts
                .iter()
                .any(|a| a.pubkey == cond && a.is_writable)
        );

        r.reduce_only = true;
        let e = order_ix(&r, &sol_market(), &keys(), auth(), Some(6_100), Some(9));
        assert!(matches!(e, Err(Error::Rejected { code, .. }) if code == "local_tpsl"));
    }

    #[test]
    fn limit_order_with_tpsl_is_one_ix() {
        let plain = req(
            OrderKind::Limit {
                price: Decimal::from(61),
                tif: TimeInForce::Gtc,
            },
            OrderSide::Sell,
            "1",
            false,
        );
        let mut r = plain.clone();
        r.stop_loss = Some(leg("65", None));
        let with = order_ix(&r, &sol_market(), &keys(), auth(), None, None).unwrap();
        let without = order_ix(&plain, &sol_market(), &keys(), auth(), None, None).unwrap();
        assert!(with.then.is_none());
        assert_ne!(with.ix.data[..8], without.ix.data[..8]);
        let cond = conditional_orders_address(auth()).unwrap();
        assert!(with.ix.accounts.iter().any(|a| a.pubkey == cond));
    }

    /// Conditional-orders account bytes, layout from the SDK's own fixture; discriminant seen
    /// on a live mainnet account. Each entry: (slot, asset, greater active, less active).
    pub fn conditional_account(slots: &[(usize, u32, bool, bool)]) -> Vec<u8> {
        const HEADER: usize = 96;
        const SLOT: usize = 112;
        let capacity = 4;
        let mut b = vec![0u8; HEADER + capacity * SLOT];
        b[..8].copy_from_slice(&[0x93, 0x74, 0xe5, 0xb1, 0xf9, 0xc8, 0x92, 0x31]);
        b[88] = slots.len() as u8;
        b[89] = capacity as u8;
        for &(slot, asset, greater, less) in slots {
            let o = HEADER + slot * SLOT;
            b[o + 56..o + 60].copy_from_slice(&asset.to_le_bytes());
            b[o + 60] = 0x01;
            b[o + 64 + 17] = u8::from(greater);
            b[o + 88 + 17] = u8::from(less);
        }
        b
    }

    /// Hangs `slot`'s below-leg on a resting order, triggering at `trigger` ticks.
    pub fn attach(data: &mut [u8], slot: usize, order: (u64, u64), trigger: u64) {
        let o = 96 + slot * 112;
        data[o + 8..o + 16].copy_from_slice(&order.0.to_le_bytes());
        data[o + 16..o + 24].copy_from_slice(&order.1.to_le_bytes());
        data[o + 88..o + 96].copy_from_slice(&trigger.to_le_bytes());
        data[o + 96..o + 104].copy_from_slice(&(trigger * 9 / 10).to_le_bytes());
    }

    #[test]
    fn active_legs_use_raw_slot_index() {
        let data =
            conditional_account(&[(1, 7, true, false), (2, 9, true, true), (3, 7, false, true)]);
        let both = [Direction::GreaterThan, Direction::LessThan];
        let leg = |index, direction| ActiveLeg {
            index,
            direction,
            buys: false,
        };
        assert_eq!(
            active_legs(&data, 7, &both).unwrap(),
            [leg(1, Direction::GreaterThan), leg(3, Direction::LessThan)]
        );
        assert_eq!(
            active_legs(&data, 9, &[Direction::LessThan]).unwrap(),
            [leg(2, Direction::LessThan)]
        );
        assert!(active_legs(&data, 42, &both).unwrap().is_empty());
    }

    #[test]
    fn execution_direction_strings() {
        assert_eq!(execution_direction(Direction::GreaterThan), "greater_than");
        assert_eq!(execution_direction(Direction::LessThan), "less_than");
    }

    #[test]
    fn create_account_builds() {
        let c = create_conditional_orders_ix(auth()).unwrap();
        assert_eq!(c.data[8..], [CONDITIONAL_ORDERS_CAPACITY]);
        assert!(c.accounts.iter().any(|a| a.pubkey == auth() && a.is_signer));
    }

    #[test]
    fn no_asset_id_refuses_tpsl() {
        let mut m = sol_market();
        m.asset_id = None;
        let u = m.units();
        let t = trigger_pair(Some(&leg("70", None)), None, true, &u)
            .unwrap()
            .unwrap();
        assert!(position_tpsl_ix(&m, &keys(), auth(), t, None).is_err());
    }

    #[test]
    fn client_order_id_uuid_and_hash() {
        assert_eq!(
            client_order_id("0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6b"),
            0x0189a3b27c4d7e8f9a0b1c2d3e4f5a6b
        );
        assert_eq!(client_order_id("abc"), client_order_id("abc"));
        assert_ne!(client_order_id("abc"), client_order_id("abd"));
    }

    #[test]
    fn slippage_cap_rounds_away_from_user() {
        assert_eq!(slippage_cap(6107, 100, true), 6169); // 6168.07 -> up
        assert_eq!(slippage_cap(6107, 100, false), 6045); // 6045.93 -> down
        assert_eq!(slippage_cap(1, 20_000, false), 1);
    }

    #[test]
    fn market_slippage_is_bounded() {
        let market = |bps| {
            let kind = OrderKind::Market {
                slippage_bps: Some(bps),
            };
            let r = req(kind, OrderSide::Sell, "1", false);
            order_ix(&r, &sol_market(), &keys(), auth(), Some(6107), None)
        };
        for bps in [0, MAX_SLIPPAGE_BPS + 1, 10_000, u32::MAX] {
            assert!(
                matches!(market(bps), Err(Error::Rejected { code, .. }) if code == "local_slippage"),
                "{bps}"
            );
        }
        // Panic sends 300 to 500
        for bps in [1, 300, 500, MAX_SLIPPAGE_BPS] {
            assert!(market(bps).is_ok(), "{bps}");
        }
    }

    #[test]
    fn limit_gtc_ix_has_exact_ticks_lots_and_accounts() {
        let auth = spk(&FakeSigner::new().pubkey());
        let r = req(
            OrderKind::Limit {
                price: Decimal::from_str("61.079").unwrap(),
                tif: TimeInForce::Gtc,
            },
            OrderSide::Buy,
            "1.239",
            false,
        );
        let p = order_ix(&r, &sol_market(), &keys(), auth, None, None).unwrap();
        assert_eq!(p.lots, 123);
        assert_eq!(p.ix.program_id, *PHOENIX_PROGRAM_ID);
        // signer = authority (readonly), trader PDA writable, orderbook + spline last.
        let a = &p.ix.accounts;
        assert!(
            a.iter()
                .any(|m| m.pubkey == auth && m.is_signer && !m.is_writable)
        );
        assert!(
            a.iter()
                .any(|m| m.pubkey == trader_pda(&auth) && m.is_writable)
        );
        assert_eq!(
            a[a.len() - 2].pubkey,
            parse_pk(&sol_market().market_pubkey).unwrap()
        );
        // Same params straight through the SDK must give identical bytes (buy rounds 61.079 down to 6107).
        let expect = LimitOrderParams::builder()
            .trader(auth)
            .trader_account(trader_pda(&auth))
            .perp_asset_map(keys().perp_asset_map)
            .orderbook(a[a.len() - 2].pubkey)
            .spline_collection(a[a.len() - 1].pubkey)
            .global_trader_index(keys().global_trader_index)
            .active_trader_buffer(keys().active_trader_buffer)
            .side(PxSide::Bid)
            .price_in_ticks(6107)
            .num_base_lots(123)
            .client_order_id(0x0189a3b27c4d7e8f9a0b1c2d3e4f5a6b)
            .build()
            .unwrap();
        let expect: Instruction = create_place_limit_order_ix(expect).unwrap().into();
        assert_eq!(p.ix.data, expect.data);
    }

    #[test]
    fn variants_differ_and_reduce_only_sets_flag() {
        let auth = spk(&FakeSigner::new().pubkey());
        let lim = |tif| OrderKind::Limit {
            price: Decimal::from(61),
            tif,
        };
        let gtc = order_ix(
            &req(lim(TimeInForce::Gtc), OrderSide::Sell, "1", false),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        )
        .unwrap();
        let po = order_ix(
            &req(lim(TimeInForce::PostOnly), OrderSide::Sell, "1", false),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        )
        .unwrap();
        let ioc = order_ix(
            &req(lim(TimeInForce::Ioc), OrderSide::Sell, "1", false),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        )
        .unwrap();
        let ro = order_ix(
            &req(lim(TimeInForce::Gtc), OrderSide::Sell, "1", true),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        )
        .unwrap();
        assert_ne!(gtc.ix.data, po.ix.data);
        assert_ne!(
            gtc.ix.data[..8],
            ioc.ix.data[..8],
            "IOC uses PlaceMarketOrder"
        );
        assert_ne!(gtc.ix.data, ro.ix.data);
        let mkt = order_ix(
            &req(
                OrderKind::Market {
                    slippage_bps: Some(50),
                },
                OrderSide::Buy,
                "0.01",
                false,
            ),
            &sol_market(),
            &keys(),
            auth,
            Some(6107),
            None,
        )
        .unwrap();
        assert_eq!(mkt.ix.data[..8], ioc.ix.data[..8]);
        // last_valid_slot lands in taking orders only (on a resting order it would expire the GTC).
        let slot = 478_617_700u64.to_le_bytes();
        let mkt_s = order_ix(
            &req(
                OrderKind::Market {
                    slippage_bps: Some(50),
                },
                OrderSide::Buy,
                "0.01",
                false,
            ),
            &sol_market(),
            &keys(),
            auth,
            Some(6107),
            Some(478_617_700),
        )
        .unwrap();
        assert!(mkt_s.ix.data.windows(8).any(|w| w == slot));
        assert!(!mkt.ix.data.windows(8).any(|w| w == slot));
        let gtc_s = order_ix(
            &req(lim(TimeInForce::Gtc), OrderSide::Sell, "1", false),
            &sol_market(),
            &keys(),
            auth,
            None,
            Some(478_617_700),
        )
        .unwrap();
        assert_eq!(gtc_s.ix.data, gtc.ix.data);
        assert!(
            order_ix(
                &req(
                    OrderKind::Market { slippage_bps: None },
                    OrderSide::Buy,
                    "1",
                    false
                ),
                &sol_market(),
                &keys(),
                auth,
                None,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn local_rejects() {
        let auth = spk(&FakeSigner::new().pubkey());
        let lim = OrderKind::Limit {
            price: Decimal::from(61),
            tif: TimeInForce::Gtc,
        };
        assert!(
            matches!(order_ix(&req(lim.clone(), OrderSide::Buy, "0.001", false), &sol_market(), &keys(), auth, None, None), Err(Error::Rejected { code, .. }) if code == "min_size")
        );
        let mut iso = sol_market();
        iso.isolated_only = true;
        assert!(
            order_ix(
                &req(lim.clone(), OrderSide::Buy, "1", false),
                &iso,
                &keys(),
                auth,
                None,
                None
            )
            .is_err()
        );
        let mut paused = sol_market();
        paused.market_status = "paused".into();
        assert!(
            order_ix(
                &req(lim, OrderSide::Buy, "1", false),
                &paused,
                &keys(),
                auth,
                None,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn stop_orders_are_unsupported() {
        let auth = spk(&FakeSigner::new().pubkey());
        let stop = OrderKind::Stop {
            trigger_price: Decimal::from(70),
            limit_price: None,
        };
        let r = order_ix(
            &req(stop, OrderSide::Buy, "1", false),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        );
        assert!(matches!(r, Err(Error::Rejected { code, .. }) if code == "unsupported"));
    }

    /// A full pack of GTC limits with TP/SL (the largest order ix) plus compute budget, signed,
    /// fits one packet.
    #[test]
    fn packed_orders_fit_one_packet() {
        let auth = spk(&FakeSigner::new().pubkey());
        let ixs: Vec<Instruction> = (0..MAX_ORDERS_PER_TX)
            .flat_map(|i| {
                let mut r = req(
                    OrderKind::Limit {
                        price: Decimal::from(60 - i as i64),
                        tif: TimeInForce::Gtc,
                    },
                    OrderSide::Buy,
                    "1",
                    false,
                );
                r.client_id = format!("0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6{i}");
                r.stop_loss = Some(leg("40", None));
                order_ix(&r, &sol_market(), &keys(), auth, None, None)
                    .unwrap()
                    .ixs()
            })
            .collect();
        let full = with_budget(MAX_CU, 1, &ixs);
        let m = compile(&auth, &full, Hash::new_from_array([9; 32])).unwrap();
        let size = wire(&[[0u8; 64]], &message_bytes(&m)).len();
        assert!(size <= MAX_TX_BYTES, "{size} bytes");
    }

    /// A move: cancel and the new order, with a stop, in one packet.
    #[test]
    fn a_move_fits_one_packet() {
        let auth = spk(&FakeSigner::new().pubkey());
        let kind = OrderKind::Limit {
            price: Decimal::from(60),
            tif: TimeInForce::PostOnly,
        };
        let mut r = req(kind, OrderSide::Buy, "1", false);
        r.stop_loss = Some(leg("40", None));
        let mut ixs = vec![cancel_ix(&sol_market(), &keys(), auth, &["6107:42".into()]).unwrap()];
        ixs.extend(
            order_ix(&r, &sol_market(), &keys(), auth, None, None)
                .unwrap()
                .ixs(),
        );
        let full = with_budget(MAX_CU, 1, &ixs);
        let m = compile(&auth, &full, Hash::new_from_array([9; 32])).unwrap();
        let size = wire(&[[0u8; 64]], &message_bytes(&m)).len();
        assert!(size <= MAX_TX_BYTES, "{size} bytes");
    }

    /// Build -> sign -> serialize, then decode the wire with the Solana SDK and check it.
    #[tokio::test]
    async fn signed_v0_tx_roundtrips() {
        let s = FakeSigner::new();
        let auth = spk(&s.pubkey());
        let p = order_ix(
            &req(
                OrderKind::Limit {
                    price: Decimal::from(61),
                    tif: TimeInForce::PostOnly,
                },
                OrderSide::Buy,
                "0.5",
                false,
            ),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        )
        .unwrap();
        let ixs = with_budget(cu_limit(250_000), 5_000, std::slice::from_ref(&p.ix));
        let m = compile(&auth, &ixs, Hash::new_from_array([9; 32])).unwrap();
        let (wire_bytes, sig) = sign_message(&m, &s, SignPurpose::Trade).await.unwrap();
        let tx: solana_transaction::versioned::VersionedTransaction =
            wincode::deserialize(&wire_bytes).unwrap();
        assert_eq!(tx.signatures.len(), 1);
        assert_eq!(bs58::encode(tx.signatures[0].as_ref()).into_string(), sig);
        let VersionedMessage::V0(dm) = &tx.message else {
            panic!("not v0")
        };
        assert_eq!(dm.account_keys[0], auth);
        assert_eq!(dm.recent_blockhash, Hash::new_from_array([9; 32]));
        assert_eq!(dm.instructions.len(), 3);
        let px = &dm.instructions[2];
        assert_eq!(
            dm.account_keys[px.program_id_index as usize],
            *PHOENIX_PROGRAM_ID
        );
        assert_eq!(px.data, p.ix.data);
        // CU limit ix: tag 2 + u32 LE.
        assert_eq!(
            dm.instructions[0].data,
            [&[2u8][..], &300_000u32.to_le_bytes()].concat()
        );
        assert_eq!(
            dm.instructions[1].data,
            [&[3u8][..], &5_000u64.to_le_bytes()].concat()
        );
        // Signature verifies over the message bytes.
        use ed25519_dalek::Verifier;
        let sig =
            ed25519_dalek::Signature::from_bytes(tx.signatures[0].as_ref().try_into().unwrap());
        s.0.verifying_key()
            .verify(&message_bytes(dm), &sig)
            .unwrap();
    }

    #[test]
    fn cancel_ix_carries_cancel_id() {
        let auth = spk(&FakeSigner::new().pubkey());
        let ix = cancel_ix(&sol_market(), &keys(), auth, &["6107:42".into()]).unwrap();
        let tail = [6107u64.to_le_bytes(), 42u64.to_le_bytes()].concat();
        assert!(ix.data.windows(16).any(|w| w == tail.as_slice()));
        assert!(cancel_ix(&sol_market(), &keys(), auth, &["nope".into()]).is_err());
    }

    #[test]
    fn collateral_builders() {
        let auth = spk(&FakeSigner::new().pubkey());
        let d = deposit_usdc_ixs(&keys(), auth, 12_500_000).unwrap();
        assert_eq!(d.len(), 3);
        assert!(
            d[2].data.ends_with(&12_500_000u64.to_le_bytes())
                || d[2]
                    .data
                    .windows(8)
                    .any(|w| w == 12_500_000u64.to_le_bytes())
        );
        assert_eq!(
            withdraw_usdc_ixs(&keys(), auth, 1_000_000).unwrap().len(),
            5
        );
        let s = deposit_sol_ixs(&keys(), auth, 10_000_000).unwrap();
        assert_eq!(s.len(), 3);
        assert!(s[1].data.ends_with(&10_000_000u64.to_le_bytes()));
        assert_eq!(withdraw_sol_ixs(&keys(), auth, 1).unwrap().len(), 1);
    }

    /// Live 2026-12-08: activation from a wallet 0.0012 SOL short of the rent.
    #[test]
    fn insufficient_sol_is_readable() {
        let logs = vec!["Transfer: insufficient lamports 26730684, need 27879040".to_string()];
        let err = json!({"InstructionError": [0, {"Custom": 1}]});
        match map_sim_error(&err, &logs, &[]) {
            Error::Rejected { code, message } => {
                assert_eq!(code, INSUFFICIENT_SOL);
                assert!(
                    message.contains(
                        "needs 0.0279 SOL, wallet has 0.0268 SOL. Add at least 0.0012 SOL"
                    ),
                    "{message}"
                );
            }
            e => panic!("{e:?}"),
        }
        assert_eq!(sol(1_000_000_000), "1.0000");
        assert_eq!(insufficient_lamports("Program log: something else"), None);
    }

    #[test]
    fn program_error_mapping() {
        let auth = spk(&FakeSigner::new().pubkey());
        let p = order_ix(
            &req(
                OrderKind::Limit {
                    price: Decimal::from(61),
                    tif: TimeInForce::Gtc,
                },
                OrderSide::Buy,
                "1",
                false,
            ),
            &sol_market(),
            &keys(),
            auth,
            None,
            None,
        )
        .unwrap();
        let ixs = with_budget(200_000, 1_000, &[p.ix]);
        let e = map_tx_error(&json!({"InstructionError": [2, {"Custom": 20481}]}), &ixs);
        match e {
            Error::Rejected { code, message } => {
                assert_eq!(code, "20481");
                assert!(message.contains("Margin"), "{message}");
            }
            e => panic!("{e:?}"),
        }
        assert!(
            matches!(map_tx_error(&json!("BlockhashNotFound"), &ixs), Error::Rejected { code, .. } if code == "BlockhashNotFound")
        );
        assert!(
            matches!(map_tx_error(&json!({"InsufficientFundsForRent": {"account_index": 0}}), &ixs), Error::Rejected { code, .. } if code == "InsufficientFundsForRent")
        );
    }

    /// Our signed order, shaped like getTransaction output, is found by its client id.
    #[tokio::test]
    async fn finds_client_order_id_in_tx() {
        let s = FakeSigner::new();
        let auth = spk(&s.pubkey());
        let r = req(
            OrderKind::Limit {
                price: Decimal::from(61),
                tif: TimeInForce::Gtc,
            },
            OrderSide::Buy,
            "1",
            false,
        );
        let p = order_ix(&r, &sol_market(), &keys(), auth, None, None).unwrap();
        let m = compile(
            &auth,
            &with_budget(200_000, 1_000, &[p.ix]),
            Hash::default(),
        )
        .unwrap();
        let tx = json!({
            "transaction": {"message": {
                "accountKeys": m.account_keys.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
                "instructions": m.instructions.iter().map(|i| json!({"programIdIndex": i.program_id_index, "data": bs58::encode(&i.data).into_string()})).collect::<Vec<_>>(),
            }},
            "meta": {"err": null},
        });
        let coid = client_order_id(&r.client_id);
        assert!(tx_has_client_order_id(&tx, coid));
        assert!(!tx_has_client_order_id(&tx, coid ^ 1));
        assert!(tx_account_keys(&tx).contains(&sol_market().market_pubkey));
        let real: Value = serde_json::from_str(include_str!("../fixtures/fill_tx.json")).unwrap();
        assert!(!tx_has_client_order_id(&real["result"], coid));
    }

    #[test]
    fn expiry_needs_clean_repeated_not_found() {
        let none = || Ok(None);
        assert_eq!(
            expiry_verdict("s", vec![none(), none(), none()]).unwrap(),
            Landed::Expired
        );
        // A lagging node first, then a node that saw it confirmed.
        assert_eq!(
            expiry_verdict(
                "s",
                vec![none(), Ok(Some((Value::Null, "confirmed".into())))]
            )
            .unwrap(),
            Landed::Ok
        );
        assert!(matches!(
            expiry_verdict("s", vec![none(), Err(Error::Timeout), none()]),
            Err(Error::Unknown(_))
        ));
        assert!(matches!(
            expiry_verdict(
                "s",
                vec![Ok(Some((Value::Null, "processed".into()))), none(), none()]
            ),
            Err(Error::Unknown(_))
        ));
    }

    #[tokio::test]
    async fn a_new_address_is_used_from_the_next_call_on() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let rpc = Rpc::new("http://127.0.0.1:9");
        rpc.set_url(&format!("http://{}", l.local_addr().unwrap()));
        let call = rpc.call("getSlot", json!([]));
        let _ = tokio::time::timeout(Duration::from_millis(300), call).await;
        assert!(l.accept().is_ok());
    }

    /// Keyed RPC URLs must never surface in errors (they end up in toasts and logs).
    #[tokio::test]
    async fn rpc_errors_never_leak_api_key() {
        let rpc = Rpc::new("http://127.0.0.1:9/?api-key=SECRET123");
        let e = rpc.call("getSlot", json!([])).await.unwrap_err();
        let s = format!("{e} {e:?}");
        assert!(!s.contains("SECRET123"), "{s}");
        let http = crate::rest::Http::new("http://127.0.0.1:9/?api-key=SECRET123&x=", 100.0);
        let e = http.get::<Value>("y").await.unwrap_err();
        assert!(!format!("{e} {e:?}").contains("SECRET123"));
    }

    #[test]
    fn priority_fee_parsing() {
        assert_eq!(
            parse_helius_fee(&json!({"priorityFeeEstimate": 12345.6})),
            Some(12346)
        );
        assert_eq!(parse_helius_fee(&json!({"nope": 1})), None);
        let r = json!([{"slot":1,"prioritizationFee":0},{"slot":2,"prioritizationFee":500},{"slot":3,"prioritizationFee":2000},{"slot":4,"prioritizationFee":9000}]);
        assert_eq!(percentile_fee(&r, 75), 9000);
        assert_eq!(percentile_fee(&json!([]), 75), MIN_PRIORITY_FEE);
        assert_eq!(clamp_fee(10, 50_000), MIN_PRIORITY_FEE);
        assert_eq!(clamp_fee(1_000_000, 50_000), 50_000);
        // User cap below the floor (or 0) is honored.
        assert_eq!(clamp_fee(10, 500), 500);
        assert_eq!(clamp_fee(9_000, 500), 500);
        assert_eq!(clamp_fee(9_000, 0), 0);
        assert_eq!(cu_limit(389_505), 467_406);
        assert_eq!(cu_limit(5_000_000), MAX_CU);
    }

    #[test]
    fn register_ixs_from_api_build_a_two_signer_tx() {
        let resp: BuildRegisterResp =
            serde_json::from_str(include_str!("../fixtures/build_register.json")).unwrap();
        let ixs: Vec<Instruction> = resp
            .instructions
            .iter()
            .map(api_ix)
            .collect::<Result<_>>()
            .unwrap();
        let payer = parse_pk("9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM").unwrap();
        let m = compile(&payer, &ixs, Hash::default()).unwrap();
        assert_eq!(m.header.num_required_signatures, 2, "payer + onboarder");
        assert_eq!(m.account_keys[0], payer);
        assert!(m.account_keys[..2].contains(&parse_pk(&resp.trader_onboarder).unwrap()));
    }

    #[test]
    fn register_tx_allow_list() {
        let resp: BuildRegisterResp =
            serde_json::from_str(include_str!("../fixtures/build_register.json")).unwrap();
        let ixs: Vec<Instruction> = resp
            .instructions
            .iter()
            .map(api_ix)
            .collect::<Result<_>>()
            .unwrap();
        let payer = parse_pk("9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM").unwrap();
        let onb = parse_pk(&resp.trader_onboarder).unwrap();
        let check = |extra: Vec<Instruction>| {
            let mut all = with_budget(200_000, 1_000, &ixs);
            all.extend(extra);
            verify_register(
                &compile(&payer, &all, Hash::default()).unwrap(),
                &payer,
                &onb,
            )
        };
        check(vec![]).unwrap();
        let unsafe_ = |r: Result<()>| matches!(r, Err(Error::Rejected { code, .. }) if code == "register_unsafe");
        let create = |lamports: u64, owner: SPubkey| {
            let mut d = vec![0u8; 4];
            d.extend(lamports.to_le_bytes());
            d.extend(100u64.to_le_bytes());
            d.extend(owner.to_bytes());
            Instruction {
                program_id: SPubkey::default(),
                accounts: vec![AccountMeta::new(payer, true), AccountMeta::new(onb, true)],
                data: d,
            }
        };
        check(vec![create(5_000_000, *PHOENIX_PROGRAM_ID)]).unwrap();
        assert!(unsafe_(check(vec![create(
            MAX_REGISTER_LAMPORTS + 1,
            *PHOENIX_PROGRAM_ID
        )])));
        assert!(unsafe_(check(vec![create(
            5_000_000,
            SPubkey::new_from_array([9; 32])
        )])));
        // System Transfer to an attacker.
        let mut t = vec![2u8, 0, 0, 0];
        t.extend(1_000_000_000u64.to_le_bytes());
        let attacker = SPubkey::new_from_array([6; 32]);
        let transfer = Instruction {
            program_id: SPubkey::default(),
            accounts: vec![
                AccountMeta::new(payer, true),
                AccountMeta::new(attacker, false),
            ],
            data: t,
        };
        assert!(unsafe_(check(vec![transfer])));
        // Unknown program (e.g. token approve).
        let other = Instruction {
            program_id: SPubkey::new_from_array([5; 32]),
            accounts: vec![AccountMeta::new(payer, true)],
            data: vec![4],
        };
        assert!(unsafe_(check(vec![other])));
        // Extra signer.
        let mut px = ixs[0].clone();
        px.accounts.push(AccountMeta::new_readonly(attacker, true));
        assert!(unsafe_(check(vec![px])));
        // Wrong onboarder expected.
        let m = compile(&payer, &ixs, Hash::default()).unwrap();
        assert!(unsafe_(verify_register(&m, &payer, &attacker)));
    }

    /// Real mainnet PlaceMarketOrder (0.04 + 0.01 SOL @ 61.11) from getTransaction.
    #[test]
    fn parse_real_fill_tx() {
        let v: Value = serde_json::from_str(include_str!("../fixtures/fill_tx.json")).unwrap();
        let f = parse_fills(&v["result"], 0).unwrap();
        assert_eq!(f.base_lots, 5);
        assert_eq!(f.quote_lots, 3_055_500);
        assert!(f.placed.is_none());
        let u = sol_market().units();
        let r = fills_to_result(&f, &u, 5, "c", "sig");
        assert_eq!(r.status, OrderStatus::Filled);
        assert_eq!(r.filled_size, 0.05);
        assert_eq!(r.avg_price, Some(61.11));
    }

    /// Two scale orders in one tx: each must report its own fill, not the sum.
    #[test]
    fn fills_belong_to_their_own_order() {
        let mut v: Value = serde_json::from_str(include_str!("../fixtures/fill_tx.json")).unwrap();
        let ids = [
            "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a60",
            "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a61",
            "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a62",
        ];
        let tx = &mut v["result"];
        let order = tx["transaction"]["message"]["instructions"][1].clone();
        let events = tx["meta"]["innerInstructions"][0].clone();
        assert_eq!(events["index"], 1);
        let base = tx["transaction"]["message"]["instructions"]
            .as_array()
            .unwrap()
            .len();
        for (i, id) in ids.iter().enumerate() {
            let mut r = req(
                OrderKind::Market { slippage_bps: None },
                OrderSide::Buy,
                "0.05",
                false,
            );
            r.client_id = (*id).into();
            let ix = order_ix(&r, &sol_market(), &keys(), auth(), Some(6111), None).unwrap();
            let mut top = order.clone();
            top["data"] = json!(bs58::encode(&ix.ix.data).into_string());
            let list = tx["transaction"]["message"]["instructions"].as_array_mut();
            // the first takes the original's place, the last one never fills
            match i {
                0 => list.unwrap()[1] = top,
                _ => list.unwrap().push(top),
            }
            if i == 1 {
                let mut g = events.clone();
                g["index"] = json!(base);
                tx["meta"]["innerInstructions"]
                    .as_array_mut()
                    .unwrap()
                    .push(g);
            }
        }
        let lots = |id| {
            parse_fills(&v["result"], client_order_id(id))
                .unwrap()
                .base_lots
        };
        assert_eq!(ids.map(lots), [5, 5, 0]);
    }

    /// A long's exits are replaced by a buy's; a short's survive it.
    #[test]
    fn an_entry_replaces_only_its_own_sides_legs() {
        let mut r = req(
            OrderKind::Market { slippage_bps: None },
            OrderSide::Buy,
            "1",
            false,
        );
        let m = sol_market();
        let mut data = conditional_account(&[(1, asset_id(&m).unwrap(), true, true)]);
        assert!(
            replaced_legs(&r, &m, &data).unwrap().is_empty(),
            "no exits of its own"
        );
        r.stop_loss = Some(leg("40", None));
        let legs = replaced_legs(&r, &m, &data).unwrap();
        let found: Vec<_> = legs.iter().map(|l| (l.index, l.direction)).collect();
        assert_eq!(found, [(1, Direction::LessThan)], "the take-profit stays");
        for flags in [64 + 17, 88 + 17] {
            data[96 + 112 + flags] |= 1 << 2;
        }
        assert!(replaced_legs(&r, &m, &data).unwrap().is_empty());
    }

    #[test]
    fn fills_status_mapping() {
        let u = sol_market().units();
        let open = Fills {
            placed: Some((6107, 9, 5)),
            ..Default::default()
        };
        let r = fills_to_result(&open, &u, 5, "c", "s");
        assert_eq!(
            (r.status, r.venue_order_id.as_deref()),
            (OrderStatus::Open, Some("6107:9"))
        );
        let none = Fills::default();
        assert_eq!(
            fills_to_result(&none, &u, 5, "c", "s").status,
            OrderStatus::Cancelled
        );
        let rej = Fills {
            rejected: Some("PostOnlyCross".into()),
            ..Default::default()
        };
        assert_eq!(
            fills_to_result(&rej, &u, 5, "c", "s").status,
            OrderStatus::Rejected
        );
        let part = Fills {
            base_lots: 2,
            quote_lots: 122_000,
            ..Default::default()
        };
        assert_eq!(
            fills_to_result(&part, &u, 5, "c", "s").status,
            OrderStatus::PartiallyFilled
        );
    }
}
