//! Slice 12 (#71): Jupiter spot quotes and swaps. Quotes live only here (id → quote), single use.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use desk_jup_predict::USDC_MINT;
use desk_jup_predict::tx::{Lookup, Tx, VerifyPolicy};
use desk_model::{
    Book, Candle, Decimal, Error, Event, Market, MarketKind, OrderKind, OrderRequest, OrderResult,
    OrderSide, OrderStatus, Position, Pubkey, Result, Side, SignPurpose, Signer, Size, SpotMoney,
    SpotQuote, SpotQuoteRequest, Subscription, Ticker, Venue, VenueAccount, VenueId, VenueStatus,
};
use desk_phoenix::tx::{Landed, MAX_CU, Rpc, after_expiry, send_and_confirm};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::app::App;
use crate::dto::{PriorityFee, PriorityLevel, SentOrder, TokenBalance, WalletToken};
use crate::order_log::OrderAction;
use crate::timing::TimedSigner;

pub(crate) mod jito;
mod pending;
pub(crate) use pending::is_on_record;
pub use pending::unconfirmed;

const JUP: &str = "https://api.jup.ag/swap/v1";
const PRICE: &str = "https://api.jup.ag/price/v3";
const TOKENS: &str = "https://api.jup.ag/tokens/v2/search";
const JUP6: &str = "JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4";
/// What a swap is paid in, and what a sell pays out. `usd` is the price of one of it.
#[derive(Clone, Copy)]
struct Money {
    mint: &'static str,
    decimals: i32,
    usd: f64,
}
const USDC: Money = Money {
    mint: USDC_MINT,
    decimals: 6,
    usd: 1.0,
};

const QUOTE_TTL_S: i64 = 30;
pub(crate) const CONFIRM_TIMEOUT: Duration = Duration::from_secs(90);
/// Address lookup table header; keys follow.
const ALT_META: usize = 56;
pub(crate) const SYSTEM: &str = "11111111111111111111111111111111";
pub(crate) const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
pub(crate) const TOKEN_2022: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
pub(crate) const ATA: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
pub(crate) const COMPUTE_BUDGET: &str = "ComputeBudget111111111111111111111111111111";
pub(crate) const WSOL: &str = "So11111111111111111111111111111111111111112";
/// Mirrored in client/src/lib/spotTrade.ts, like the fee cap below.
const MAX_SLIPPAGE_BPS: u32 = 2_000;
/// 0.05 SOL: the most a user may set as their own cap.
const MAX_PRIORITY_LAMPORTS: u32 = 50_000_000;
/// Pairs have no fee setting: Jupiter's own default ("auto", at most 0.005 SOL), now enforced.
const PAIR_FEE: PriorityFee = PriorityFee {
    level: PriorityLevel::Auto,
    max_lamports: 5_000_000,
};
/// Kept back when selling "all" SOL: network fees and token account rent.
pub(crate) const SOL_RESERVE_LAMPORTS: u64 = 10_000_000;

/// User is the only signer; Jupiter v6 plus the setup programs its swap txs add.
const SWAP_POLICY: VerifyPolicy = VerifyPolicy {
    cosigners: &[],
    programs: &[JUP6, COMPUTE_BUDGET, SYSTEM, TOKEN, TOKEN_2022, ATA],
};

struct Stored {
    quote: SpotQuote,
    /// Jupiter's quote, sent back verbatim to build the tx.
    raw: Value,
    in_raw: u64,
    out_raw: u64,
    slippage_bps: u16,
}

static QUOTES: LazyLock<Mutex<HashMap<String, Stored>>> = LazyLock::new(Default::default);
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

pub(crate) fn reject(code: &str, message: impl Into<String>) -> Error {
    Error::Rejected {
        code: code.into(),
        message: message.into(),
    }
}

fn now_s() -> i64 {
    crate::app::unix_ms() / 1000
}

impl PriorityFee {
    /// The cap to enforce, in lamports; refuses settings outside the hard limits.
    fn cap(self) -> Result<u64> {
        match self.level {
            PriorityLevel::Off => Ok(0),
            _ if (1..=MAX_PRIORITY_LAMPORTS).contains(&self.max_lamports) => {
                Ok(self.max_lamports.into())
            }
            _ => Err(reject(
                "priority_fee_invalid",
                format!("max priority fee must be 1 to {MAX_PRIORITY_LAMPORTS} lamports"),
            )),
        }
    }

    /// Jupiter's `prioritizationFeeLamports`. Asks for 1% under the cap, so a price Jupiter rounds
    /// up doesn't fail `check_priority`.
    fn request(self) -> Value {
        let level = match self.level {
            PriorityLevel::Off => return json!(0),
            PriorityLevel::Auto => "high",
            PriorityLevel::Fast => "veryHigh",
        };
        let max = self.max_lamports - self.max_lamports / 100;
        json!({"priorityLevelWithMaxLamports": {"maxLamports": max, "priorityLevel": level}})
    }
}

pub(crate) fn check_fee(fee: PriorityFee) -> Result<()> {
    fee.cap().map(drop)
}

pub(crate) fn validate(req: &SpotQuoteRequest) -> Result<()> {
    Pubkey::from_base58(&req.mint).map_err(|_| reject("mint_invalid", "not a token mint"))?;
    if req.mint == USDC_MINT {
        return Err(reject("mint_invalid", "USDC is what spot trades settle in"));
    }
    if req.money == SpotMoney::Sol && req.mint == WSOL {
        return Err(reject("mint_invalid", "SOL trades against USDC only"));
    }
    if !(1..=MAX_SLIPPAGE_BPS).contains(&req.slippage_bps) {
        return Err(reject(
            "slippage_invalid",
            format!("slippage must be 1 to {MAX_SLIPPAGE_BPS} bps"),
        ));
    }
    Ok(())
}

pub async fn quote(req: SpotQuoteRequest) -> Result<SpotQuote> {
    validate(&req)?;
    let ids = match req.money {
        SpotMoney::Usdc => req.mint.clone(),
        SpotMoney::Sol => format!("{},{WSOL}", req.mint),
    };
    let prices = jup(HTTP.get(PRICE).query(&[("ids", ids)])).await?;
    let px = &prices[&req.mint];
    let (Some(usd), Some(decimals)) = (px["usdPrice"].as_f64(), px["decimals"].as_i64()) else {
        return Err(reject("no_price", "Jupiter has no price for this token"));
    };
    let money = match req.money {
        SpotMoney::Usdc => USDC,
        SpotMoney::Sol => Money {
            mint: WSOL,
            decimals: 9,
            usd: (prices[WSOL]["usdPrice"].as_f64())
                .filter(|p| *p > 0.0)
                .ok_or_else(|| reject("no_price", "Jupiter has no SOL price right now"))?,
        },
    };
    let (in_mint, out_mint, amount) = plan(&req, usd, decimals as i32, &money)?;
    let (amount_s, slippage) = (amount.to_string(), req.slippage_bps.to_string());
    #[allow(unused_mut)]
    let mut params = vec![
        ("inputMint", in_mint.as_str()),
        ("outputMint", &out_mint),
        ("amount", &amount_s),
        ("slippageBps", &slippage),
        ("restrictIntermediateTokens", "true"),
    ];
    // fork tests: prop AMMs price off live oracles, return 0 on a stale fork
    #[cfg(test)]
    if std::env::var_os("SURFPOOL_RPC").is_some() {
        params.push(("dexes", "Whirlpool,Raydium CLMM,Meteora DLMM,Raydium"));
    }
    let raw = jup(HTTP.get(format!("{JUP}/quote")).query(&params)).await?;
    let stored = parse_quote(
        raw,
        &req.mint,
        req.side,
        amount,
        req.slippage_bps,
        usd,
        decimals as i32,
        &money,
        now_s(),
    )?;
    let q = stored.quote.clone();
    let mut quotes = QUOTES.lock().unwrap_or_else(|e| e.into_inner());
    quotes.retain(|_, s| s.quote.expires_at > now_s());
    quotes.insert(q.quote_id.clone(), stored);
    Ok(q)
}

/// (input mint, output mint, raw input amount). Buys spend `money`, sells spend the token.
fn plan(
    req: &SpotQuoteRequest,
    usd_px: f64,
    decimals: i32,
    money: &Money,
) -> Result<(String, String, u64)> {
    let (Size::Base(v) | Size::Usd(v)) = &req.size;
    let invalid = || reject("size_invalid", "size too small or invalid");
    // exact: a typed amount or a whole balance must not round up past itself
    let exact = |v: &Decimal, decimals: i32| {
        u32::try_from(decimals)
            .ok()
            .and_then(|d| 10u64.checked_pow(d))
            .and_then(|unit| v.checked_mul(Decimal::from(unit)))
            .and_then(|raw| u64::try_from(raw.trunc()).ok())
            .filter(|raw| *raw > 0)
            .ok_or_else(invalid)
    };
    let usd: f64 = v.to_string().parse().unwrap_or(0.0);
    let (in_mint, out_mint, amount, dec) = match (req.side, &req.size) {
        (OrderSide::Sell, Size::Base(v)) => {
            return Ok((req.mint.clone(), money.mint.into(), exact(v, decimals)?));
        }
        (OrderSide::Buy, _) if req.spend.is_some() => {
            let spend = req.spend.unwrap_or_default();
            return Ok((
                money.mint.into(),
                req.mint.clone(),
                exact(&spend, money.decimals)?,
            ));
        }
        (OrderSide::Sell, Size::Usd(_)) => (req.mint.as_str(), money.mint, usd / usd_px, decimals),
        (OrderSide::Buy, size) => {
            let usd = match size {
                Size::Usd(_) => usd,
                Size::Base(_) => usd * usd_px,
            };
            (
                money.mint,
                req.mint.as_str(),
                usd / money.usd,
                money.decimals,
            )
        }
    };
    let raw = (amount * 10f64.powi(dec)).floor();
    if !(raw >= 1.0 && raw < u64::MAX as f64) {
        return Err(invalid());
    }
    Ok((in_mint.into(), out_mint.into(), raw as u64))
}

#[allow(clippy::too_many_arguments)]
fn parse_quote(
    raw: Value,
    mint: &str,
    side: OrderSide,
    amount: u64,
    asked_slippage_bps: u32,
    usd_px: f64,
    decimals: i32,
    money: &Money,
    now: i64,
) -> Result<Stored> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let num = |k: &str| raw[k].as_str().and_then(|s| s.parse::<u64>().ok());
    let (Some(in_raw), Some(out_raw), Some(min_out)) = (
        num("inAmount"),
        num("outAmount"),
        num("otherAmountThreshold"),
    ) else {
        return Err(Error::Decode("jupiter quote amounts".into()));
    };
    let slippage_bps = raw["slippageBps"].as_u64().unwrap_or(u64::MAX);
    let buy = side == OrderSide::Buy;
    let (in_mint, out_mint) = if buy {
        (money.mint, mint)
    } else {
        (mint, money.mint)
    };
    if raw["inputMint"] != in_mint
        || raw["outputMint"] != out_mint
        || raw["swapMode"] != "ExactIn"
        || in_raw != amount
        || out_raw == 0
        || slippage_bps != u64::from(asked_slippage_bps)
        // the tx binds outAmount + slippage; the threshold must be what they imply
        || (min_out as u128) < out_raw as u128 * (10_000 - slippage_bps as u128) / 10_000
    {
        return Err(reject(
            "quote_mismatch",
            "Jupiter quote differs from the request",
        ));
    }
    let ui = |n: u64, is_money: bool| {
        n as f64 / 10f64.powi(if is_money { money.decimals } else { decimals })
    };
    let (in_amount, out_amount) = (ui(in_raw, buy), ui(out_raw, !buy));
    let (in_usd, out_usd) = if buy {
        (in_amount * money.usd, out_amount * usd_px)
    } else {
        (in_amount * usd_px, out_amount * money.usd)
    };
    let route_label = raw["routePlan"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["swapInfo"]["label"].as_str())
        .collect::<Vec<_>>()
        .join(" + ");
    let quote = SpotQuote {
        in_mint: in_mint.into(),
        out_mint: out_mint.into(),
        in_amount,
        out_amount,
        in_usd,
        out_usd,
        ref_px: usd_px,
        cost_usd: in_usd - out_usd,
        price_impact_pct: raw["priceImpactPct"].as_str().unwrap_or("").into(),
        route_label,
        quote_id: format!("{}-{}", now, NEXT.fetch_add(1, Ordering::Relaxed)),
        expires_at: now + QUOTE_TTL_S,
    };
    Ok(Stored {
        quote,
        raw,
        in_raw,
        out_raw,
        slippage_bps: slippage_bps as u16,
    })
}

/// The token a quote buys; None when it sells one. SOL is money unless USDC is on the other side.
fn bought(q: &SpotQuote) -> Option<&str> {
    (q.in_mint == USDC_MINT || (q.in_mint == WSOL && q.out_mint != USDC_MINT))
        .then_some(q.out_mint.as_str())
}

fn take(id: &str, now: i64) -> Result<Stored> {
    let s = QUOTES.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    s.filter(|s| s.quote.expires_at > now)
        .ok_or_else(|| reject("quote_expired", "quote expired or already used"))
}

pub async fn swap(
    app: &App,
    quote_id: &str,
    fee: PriorityFee,
    refuse_freezable: bool,
) -> Result<SentOrder> {
    let signer = app.signer(desk_signer::MAIN).await?;
    let book = pending::Book::new(app.data_dir());
    send(app, &signer, quote_id, fee, refuse_freezable, &book).await
}

/// A swap nobody at the window asked for just now: the window journals it from the book.
/// Never prompts for a key and never buys a token its issuer can freeze.
pub(crate) async fn auto_swap(app: &App, quote_id: &str, fee: PriorityFee) -> Result<SentOrder> {
    let signer = app.signer(desk_signer::MAIN).await?;
    if signer.is_locked() || app.keys().mode() == desk_signer::TouchIdMode::EveryTrade {
        return Err(reject("locked", "Desk is locked"));
    }
    let book = pending::Book::auto(app.data_dir());
    let _busy = pending::Busy::new(quote_id);
    send(app, &signer, quote_id, fee, true, &book).await
}

async fn send(
    app: &App,
    signer: &dyn Signer,
    quote_id: &str,
    fee: PriorityFee,
    refuse_freezable: bool,
    book: &pending::Book,
) -> Result<SentOrder> {
    let (token, what) = (QUOTES.lock().unwrap_or_else(|e| e.into_inner()))
        .get(quote_id)
        .map(|s| said(&s.quote))
        .unwrap_or_else(|| (None, "swap of an expired quote".into()));
    let action = OrderAction::Swap;
    let mut line = app.log_start(VenueId::Solana, action, token.as_deref(), what);
    line.named(quote_id);
    let sent = send_swap(app, signer, quote_id, fee, refuse_freezable, book).await;
    line.sent(&sent);
    sent
}

/// The token bought or sold, and the swap in words.
fn said(q: &SpotQuote) -> (Option<String>, String) {
    let (side, token) = match bought(q) {
        Some(mint) => ("buy", mint),
        None => ("sell", q.in_mint.as_str()),
    };
    let what = format!("{side}: {} in, about {} out", q.in_amount, q.out_amount);
    (Some(token.to_owned()), what)
}

async fn send_swap(
    app: &App,
    signer: &dyn Signer,
    quote_id: &str,
    fee: PriorityFee,
    refuse_freezable: bool,
    book: &pending::Book,
) -> Result<SentOrder> {
    fee.cap()?;
    let mint = (QUOTES.lock().unwrap_or_else(|e| e.into_inner()))
        .get(quote_id)
        .and_then(|s| bought(&s.quote).map(str::to_owned));
    let rpc = Rpc::new(&crate::rpc_url());
    if let Some(mint) = mint {
        app.check_open()?;
        if refuse_freezable {
            let mint = desk_phoenix::tx::spk(&Pubkey::from_base58(&mint)?);
            check_not_freezable(rpc.account_data(&mint).await?.as_deref())?;
        }
    }
    let timed = TimedSigner::new(signer);
    let (result, fee_usd) = execute(&rpc, &timed, quote_id, fee, Some(book)).await?;
    Ok(SentOrder {
        fee_usd,
        ..timed.sent(result)
    })
}

/// SPL mint (Token and Token-2022 share this part): the freeze authority's option tag is the
/// little-endian u32 at 46.
fn check_not_freezable(mint: Option<&[u8]>) -> Result<()> {
    match mint.filter(|d| d.len() >= 82).map(|d| &d[46..50]) {
        Some([0, 0, 0, 0]) => Ok(()),
        Some(_) => Err(reject(
            "token_unsafe",
            "freeze authority is on: the issuer can lock your tokens",
        )),
        None => Err(reject("token_unsafe", "couldn't read the token's mint")),
    }
}

/// What the wallet can sell of `mint`. SOL is the wallet's own, less a reserve for fees.
pub async fn balance(app: &App, mint: &str) -> Result<TokenBalance> {
    let mint_key =
        Pubkey::from_base58(mint).map_err(|_| reject("mint_invalid", "not a token mint"))?;
    let owner = app.owner()?;
    let rpc = Rpc::new(&crate::rpc_url());
    if mint == WSOL {
        let lamports = rpc.balance(&desk_phoenix::tx::spk(&owner)).await?;
        let free = lamports.saturating_sub(SOL_RESERVE_LAMPORTS);
        return Ok(TokenBalance {
            amount: Decimal::new(free as i64, 9).to_string(),
            decimals: 9,
        });
    }
    let params = json!([owner.to_string(), {"mint": mint},
        {"encoding": "jsonParsed", "commitment": "confirmed"}]);
    let r = rpc.call("getTokenAccountsByOwner", params).await?;
    ata_balance(&r, &owner, &mint_key)
}

/// Only the associated token account counts: it is the one Jupiter sells from.
fn ata_balance(r: &Value, owner: &Pubkey, mint: &Pubkey) -> Result<TokenBalance> {
    let accounts = (r["value"].as_array()).ok_or_else(|| Error::Decode("token accounts".into()))?;
    let ata_program = desk_phoenix::tx::spk(&Pubkey::from_base58(ATA)?);
    for a in accounts {
        let program = Pubkey::from_base58(a["account"]["owner"].as_str().unwrap_or(""))?;
        let seeds = [&owner.0[..], &program.0, &mint.0];
        let ata = solana_pubkey::Pubkey::find_program_address(&seeds, &ata_program).0;
        if a["pubkey"] != ata.to_string().as_str() {
            continue;
        }
        let held = &a["account"]["data"]["parsed"]["info"]["tokenAmount"];
        return match (held["uiAmountString"].as_str(), held["decimals"].as_u64()) {
            (Some(amount), Some(decimals)) => Ok(TokenBalance {
                amount: amount.into(),
                decimals: decimals as u8,
            }),
            _ => Err(Error::Decode("token amount".into())),
        };
    }
    Ok(TokenBalance {
        amount: "0".into(),
        decimals: 0,
    })
}

/// Jupiter's swap tx for `s`, its last valid block height and its lookup-table keys.
async fn build_swap(
    rpc: &Rpc,
    user: &Pubkey,
    s: &Stored,
    fee: Value,
) -> Result<(Tx, u64, Vec<[u8; 32]>)> {
    let built = jup(HTTP.post(format!("{JUP}/swap")).json(&json!({
        "quoteResponse": s.raw,
        "userPublicKey": user.to_string(),
        "wrapAndUnwrapSol": true,
        "dynamicComputeUnitLimit": true,
        "prioritizationFeeLamports": fee,
    })))
    .await?;
    let (Some(b64), Some(last_valid)) = (
        built["swapTransaction"].as_str(),
        built["lastValidBlockHeight"].as_u64(),
    ) else {
        return Err(Error::Decode("jupiter swap tx".into()));
    };
    let tx = Tx::from_b64(b64)?;
    let lookups = tx.lookups()?;
    let mut tables = vec![];
    for l in &lookups {
        let addr = desk_phoenix::tx::spk(&Pubkey(l.table));
        tables.push(rpc.account_data(&addr).await?.unwrap_or_default());
    }
    let loaded = alt_keys(&lookups, &tables)?;
    Ok((tx, last_valid, loaded))
}

/// The fill and its network + priority fee in USD. `book` holds the swap from before the send
/// until its outcome is known (then the UI journals it).
async fn execute(
    rpc: &Rpc,
    signer: &dyn Signer,
    quote_id: &str,
    fee: PriorityFee,
    book: Option<&pending::Book>,
) -> Result<(OrderResult, Option<f64>)> {
    // protected swaps pay the tip instead of a priority fee
    let tip = jito::tip();
    let (fee_cap, fee) = match tip {
        Some(tip) => (0, jito::request(tip)),
        None => (fee.cap()?, fee.request()),
    };
    let stored = take(quote_id, now_s())?;
    let user = signer.pubkey();
    let (mut tx, last_valid, loaded) = build_swap(rpc, &user, &stored, fee).await?;
    check(&tx, &user, &loaded, &stored, fee_cap, tip)?;
    if stored.quote.in_mint == WSOL && bought(&stored.quote).is_some() {
        let lamports = rpc.balance(&desk_phoenix::tx::spk(&user)).await?;
        let costs = fee_cap + u64::from(tip.unwrap_or(0));
        keeps_reserve(lamports, stored.in_raw, costs)?;
    }
    if let (Some(e), _, logs) = rpc.simulate(&tx.to_bytes()).await? {
        tracing::debug!(?logs, "spot swap simulation failed");
        return Err(reject("simulation_failed", e.to_string()));
    }
    let sig = tx.sign_user(signer, SignPurpose::Trade).await?.to_base58();
    let q = &stored.quote;
    if let Some(book) = book {
        book.add(pending::Pending {
            owner: user.to_string(),
            quote: q.clone(),
            sig: sig.clone(),
            last_valid,
            sent_at: crate::app::unix_ms(),
            auto: book.is_auto,
        })?;
    }
    // Unknown leaves it in the book for `unconfirmed`
    let sent = match tip {
        Some(_) => jito::send_and_confirm(rpc, &tx.to_bytes(), &sig, last_valid).await,
        None => send_and_confirm(rpc, &tx.to_bytes(), &sig, last_valid, CONFIRM_TIMEOUT).await,
    };
    let forget = || {
        let r = book.map(|b| b.remove(std::slice::from_ref(&q.quote_id)));
        if let Some(Err(e)) = r {
            tracing::warn!(error = %e, "settled swap still on record");
        }
    };
    match sent.inspect_err(|e| {
        if matches!(e, Error::Rejected { .. }) {
            forget();
        }
    })? {
        // stays in the book: the UI says once it is journaled
        Landed::Ok => {}
        Landed::Failed(e) => {
            forget();
            return Err(reject("swap_failed", format!("{sig}: {e}")));
        }
        Landed::Expired => {
            forget();
            let why = match tip {
                None => "",
                Some(_) => {
                    ". No Jito block took it, and Desk doesn't send it the public way while \
                     protection is on. Raise the tip or try again"
                }
            };
            return Err(reject("expired", format!("{sig} never landed{why}")));
        }
    }
    Ok(settle(rpc, q, &user.to_string(), &sig).await)
}

/// A buy paid in SOL leaves enough for later fees, and for the rent of the token's new account.
fn keeps_reserve(lamports: u64, spend: u64, fee_cap: u64) -> Result<()> {
    let need = (spend.saturating_add(fee_cap)).saturating_add(SOL_RESERVE_LAMPORTS);
    if lamports >= need {
        return Ok(());
    }
    let sol = |l: u64| l as f64 / 1e9;
    Err(reject(
        "not_enough_sol",
        format!(
            "this needs {} SOL with fees and the {} SOL Desk keeps back, the wallet has {}",
            sol(need),
            sol(SOL_RESERVE_LAMPORTS),
            sol(lamports)
        ),
    ))
}

/// The fill of a landed swap, from its transaction. The input is exact (`check` pins it); the
/// output is what arrived. Fee: network + priority, at the SOL price now, None when unread.
async fn settle(rpc: &Rpc, q: &SpotQuote, owner: &str, sig: &str) -> (OrderResult, Option<f64>) {
    let tx = landed_tx(rpc, sig).await;
    let got = tx
        .as_ref()
        .and_then(|t| received(t, owner, &q.out_mint))
        .unwrap_or(q.out_amount);
    let lamports = (tx.as_ref()).and_then(|t| Some(t["meta"]["fee"].as_u64()? + jito::tip_paid(t)));
    let fee_usd = match lamports {
        Some(l) => sol_usd().await.map(|px| l as f64 / 1e9 * px),
        None => None,
    };
    let buy = bought(q).is_some();
    let filled_size = if buy { got } else { q.in_amount };
    // USD, also when paid in SOL: at the SOL price of the quote
    let usd = match buy {
        true => q.in_usd,
        false => got * (q.out_usd / q.out_amount),
    };
    let result = OrderResult {
        client_id: q.quote_id.clone(),
        venue_order_id: None,
        status: OrderStatus::Filled,
        filled_size,
        avg_price: Some(usd / filled_size),
        tx_signature: Some(sig.to_owned()),
        message: None,
    };
    (result, fee_usd)
}

/// A node can know the signature before it serves the transaction.
/// shortcut: gives up after 3 reads and the quoted amount is recorded; re-read later if RPC
/// nodes turn out slower.
async fn landed_tx(rpc: &Rpc, sig: &str) -> Option<Value> {
    for i in 0..3 {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        if let Ok(t) = rpc.transaction(sig).await
            && !t.is_null()
        {
            return Some(t);
        }
    }
    None
}

/// Prices of up to 49 tokens, with what is needed to judge them.
pub(crate) async fn prices(mints: &[String]) -> Result<crate::auto::Prices> {
    let ids = format!("{},{WSOL}", mints.join(","));
    let r = jup(HTTP.get(PRICE).query(&[("ids", ids)])).await?;
    let rows = (r.as_object()).ok_or_else(|| Error::Decode("jupiter prices".into()))?;
    let of: HashMap<String, crate::auto::Px> = (rows.iter())
        .filter_map(|(mint, px)| {
            Some((
                mint.clone(),
                crate::auto::Px {
                    usd: px["usdPrice"].as_f64()?,
                    liquidity: px["liquidity"].as_f64()?,
                    slot: px["blockId"].as_u64()?,
                },
            ))
        })
        .collect();
    let now = of.values().map(|p| p.slot).max().unwrap_or(0);
    Ok(crate::auto::Prices { of, now })
}

/// Ticker, and whether Jupiter's audit flags the token as suspicious.
pub(crate) async fn token_info(mint: &str) -> Result<(String, bool)> {
    let r = jup(HTTP.get(TOKENS).query(&[("query", mint)])).await?;
    let t = (r.as_array().into_iter().flatten())
        .find(|t| t["id"] == mint)
        .ok_or_else(|| reject("no_token", "Jupiter doesn't know this token"))?;
    let ticker = t["symbol"].as_str().unwrap_or("?").to_owned();
    Ok((ticker, t["audit"]["isSus"] == true))
}

async fn sol_usd() -> Option<f64> {
    let r = jup(HTTP.get(PRICE).query(&[("ids", WSOL)])).await.ok()?;
    r[WSOL]["usdPrice"].as_f64()
}

/// Every token the wallet holds except USDC, with its value when Jupiter has a price that its
/// liquidity can back. SOL itself isn't a token account and isn't here.
pub async fn tokens(app: &App) -> Result<Vec<WalletToken>> {
    let owner = app.owner()?.to_string();
    let rpc = Rpc::new(&crate::rpc_url());
    let of = |program: &'static str| {
        let params = json!([owner, {"programId": program},
            {"encoding": "jsonParsed", "commitment": "confirmed"}]);
        rpc.call("getTokenAccountsByOwner", params)
    };
    let (a, b) = tokio::try_join!(of(TOKEN), of(TOKEN_2022))?;
    let held = held_tokens(&[a, b])?;
    let mints: Vec<&str> = held.iter().map(|(m, _)| m.as_str()).collect();
    let mut prices = serde_json::Map::new();
    // the price endpoint takes 50 at a time
    for ids in mints.chunks(50) {
        let r = jup(HTTP.get(PRICE).query(&[("ids", ids.join(","))])).await?;
        prices.extend(r.as_object().cloned().unwrap_or_default());
    }
    Ok(held
        .into_iter()
        .map(|(mint, amount)| WalletToken {
            usd: prices.get(&mint).and_then(|px| token_usd(px, amount)),
            mint,
            amount,
        })
        .collect())
}

/// (mint, amount) over all accounts; no USDC, no empty accounts, no NFTs.
fn held_tokens(replies: &[Value]) -> Result<Vec<(String, f64)>> {
    let mut held = std::collections::BTreeMap::<String, f64>::new();
    for r in replies {
        let accounts =
            (r["value"].as_array()).ok_or_else(|| Error::Decode("token accounts".into()))?;
        for a in accounts {
            let info = &a["account"]["data"]["parsed"]["info"];
            let amount = &info["tokenAmount"];
            let (Some(mint), Some(ui)) = (
                info["mint"].as_str(),
                amount["uiAmountString"]
                    .as_str()
                    .and_then(|s| s.parse::<f64>().ok()),
            ) else {
                return Err(Error::Decode("token amount".into()));
            };
            if ui > 0.0 && amount["decimals"] != 0 && mint != USDC_MINT {
                *held.entry(mint.into()).or_default() += ui;
            }
        }
    }
    Ok(held.into_iter().collect())
}

/// None when the price can't be real money: more value than the token's whole liquidity.
fn token_usd(px: &Value, amount: f64) -> Option<f64> {
    let usd = px["usdPrice"].as_f64()? * amount;
    (usd <= px["liquidity"].as_f64()?).then_some(usd)
}

/// Spot leg of a multi-leg pair: market orders by base size, each a Jupiter quote + swap.
/// Data reads are unsupported (spot data comes from desk-server).
pub struct JupSpotVenue {
    rpc: Rpc,
    /// client id -> why its swap is unconfirmed (names the signature).
    unknown: Mutex<HashMap<String, String>>,
}

impl Default for JupSpotVenue {
    fn default() -> Self {
        Self {
            rpc: Rpc::new(&crate::rpc_url()),
            unknown: Mutex::default(),
        }
    }
}

/// (mint, amount) of every token account in a `getTokenAccountsByOwner` answer.
fn token_balances(r: &Value) -> Result<Vec<(String, f64)>> {
    let accounts = (r["value"].as_array()).ok_or_else(|| Error::Decode("token accounts".into()))?;
    (accounts.iter())
        .map(|a| {
            let info = &a["account"]["data"]["parsed"]["info"];
            let amount = info["tokenAmount"]["uiAmountString"].as_str();
            match (info["mint"].as_str(), amount.and_then(|a| a.parse().ok())) {
                (Some(mint), Some(amount)) => Ok((mint.to_owned(), amount)),
                _ => Err(Error::Decode("token amount".into())),
            }
        })
        .collect()
}

fn holding((mint, size): (String, f64)) -> Position {
    Position {
        venue: VenueId::Solana,
        kind: MarketKind::Spot,
        symbol: mint,
        side: Side::Long,
        size,
        entry: 0.0,
        mark: 0.0,
        u_pnl: 0.0,
        margin: 0.0,
        liq_px: None,
        equity_usd: 0.0,
        claimable: None,
        position_pubkey: None,
        take_profit: None,
        stop_loss: None,
        margin_mode: None,
    }
}

fn data_only() -> Error {
    reject("unsupported", "spot data comes from desk-server")
}

#[async_trait]
impl Venue for JupSpotVenue {
    fn id(&self) -> VenueId {
        VenueId::Solana
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Err(data_only())
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Err(data_only())
    }
    async fn book(&self, _: &str) -> Result<Book> {
        Err(data_only())
    }
    async fn candles(&self, _: &str, _: &str, _: i64, _: i64) -> Result<Vec<Candle>> {
        Err(data_only())
    }
    /// Only the token balances, as long positions: a pair compares them before and after a swap
    /// whose answer was lost.
    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        let mut held = vec![];
        for program in [TOKEN, TOKEN_2022] {
            let params = json!([owner.to_string(), {"programId": program},
                {"encoding": "jsonParsed", "commitment": "confirmed"}]);
            let r = self.rpc.call("getTokenAccountsByOwner", params).await?;
            held.extend(token_balances(&r)?);
        }
        let lamports = self.rpc.balance(&desk_phoenix::tx::spk(owner)).await?;
        held.push((WSOL.to_owned(), lamports as f64 / 1e9));
        Ok(VenueAccount {
            venue: VenueId::Solana,
            status: VenueStatus::Ok,
            equity_usd: 0.0,
            u_pnl: 0.0,
            positions: held.into_iter().map(holding).collect(),
            open_orders: vec![],
            collateral_usd: None,
            available_usd: None,
            margin_used_usd: None,
            balances: vec![],
            pools: vec![],
            twaps: vec![],
        })
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Err(data_only())
    }
    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        let (
            OrderKind::Market {
                slippage_bps: Some(slippage_bps),
            },
            Size::Base(_),
        ) = (&req.kind, &req.size)
        else {
            return Err(reject(
                "unsupported",
                "spot takes market orders by base size",
            ));
        };
        let q = quote(SpotQuoteRequest {
            mint: req.symbol.clone(),
            side: req.side,
            size: req.size.clone(),
            slippage_bps: *slippage_bps,
            money: SpotMoney::Usdc,
            spend: None,
        })
        .await?;
        match execute(&self.rpc, signer, &q.quote_id, PAIR_FEE, None).await {
            Ok((r, _)) => Ok(OrderResult {
                client_id: req.client_id.clone(),
                ..r
            }),
            Err(Error::Unknown(why)) => {
                let mut u = self.unknown.lock().unwrap_or_else(|e| e.into_inner());
                u.insert(req.client_id.clone(), why.clone());
                Err(Error::Unknown(why))
            }
            Err(e) => Err(e),
        }
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(reject("unsupported", "swaps can't be cancelled"))
    }
    /// shortcut: never re-checks the signature. The pair then goes by how the balance moved;
    /// look the signature up on-chain if swaps time out often.
    async fn order_status(&self, _: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let u = self.unknown.lock().unwrap_or_else(|e| e.into_inner());
        let why = u.get(client_id).map_or("no swap on record", String::as_str);
        Err(Error::Unknown(format!("swap {why}; check the wallet")))
    }
}

/// `inAmount ‖ outAmount ‖ slippageBps` of a Jupiter v6 exact-in swap ix; None for any other ix.
/// Positions from the v6 IDL: v1 routes end with them (plus a u8 platform fee), later ones start
/// with them (after a u8 id when accounts are shared).
fn swap_args(data: &[u8]) -> Option<&[u8]> {
    const LEN: usize = 8 + 8 + 2;
    let at = match data.get(..8)? {
        // route, shared_accounts_route
        [0xe5, 0x17, 0xcb, 0x97, 0x7a, 0xe3, 0xad, 0x2a]
        | [0xc1, 0x20, 0x9b, 0x33, 0x41, 0xd6, 0x9c, 0x81] => data.len().checked_sub(LEN + 1)?,
        // route_v2, route_with_attestation
        [0xbb, 0x64, 0xfa, 0xcc, 0x31, 0xc4, 0xaf, 0x14]
        | [0xa0, 0x75, 0x2c, 0x34, 0xdc, 0x4d, 0x51, 0x40] => 8,
        // shared_accounts_route_v2, shared_accounts_route_with_attestation
        [0xd1, 0x98, 0x53, 0x93, 0x7c, 0xfe, 0xd8, 0xe9]
        | [0x25, 0x2e, 0xf9, 0x7e, 0xc9, 0xa2, 0x38, 0xca] => 9,
        _ => return None,
    };
    data.get(at..at + LEN).filter(|_| at >= 8)
}

/// The tx's compute-budget ixs may cost at most `cap` lamports of priority fee
/// (unit limit × µlamport price, rounded up, as the runtime charges it).
fn check_priority(tx: &Tx, loaded: &[[u8; 32]], cap: u64) -> Result<()> {
    let bad = |m: String| Err(reject("tx_verify_failed", m));
    let (mut limit, mut price) = (None, None);
    for (_, data) in tx.ixs_of(COMPUTE_BUDGET, loaded)? {
        let is_repeat = match data[..] {
            [2, a, b, c, d] => limit.replace(u32::from_le_bytes([a, b, c, d])).is_some(),
            [3, ref p @ ..] if p.len() == 8 => price
                .replace(u64::from_le_bytes(p.try_into().unwrap()))
                .is_some(),
            // RequestHeapFrame, SetLoadedAccountsDataSizeLimit: free
            [1 | 4, _, _, _, _] => false,
            _ => return bad("unknown compute budget instruction".into()),
        };
        if is_repeat {
            return bad("repeated compute budget instruction".into());
        }
    }
    // no limit set: assume the most a tx can use
    let units = limit.unwrap_or(MAX_CU).min(MAX_CU);
    let fee = (u128::from(units) * u128::from(price.unwrap_or(0))).div_ceil(1_000_000);
    if fee > u128::from(cap) {
        return bad(format!(
            "priority fee of {fee} lamports is above your {cap} cap"
        ));
    }
    Ok(())
}

/// Signer/program policy and priority fee cap, then the one Jupiter ix must pay into the quoted
/// output mint with the quoted amounts and the slippage the user chose (`parse_quote` pins it).
fn check(
    tx: &Tx,
    user: &Pubkey,
    loaded: &[[u8; 32]],
    s: &Stored,
    max_priority_lamports: u64,
    tip: Option<u32>,
) -> Result<()> {
    tx.verify(user, &SWAP_POLICY, loaded)?;
    check_priority(tx, loaded, max_priority_lamports)?;
    let bad = |m: &str| Err(reject("tx_verify_failed", m));
    funds_stay_with(tx, user, loaded, tip)?;
    let Ok([(accounts, data)]) = <[_; 1]>::try_from(tx.ixs_of(JUP6, loaded)?) else {
        return bad("expected one Jupiter instruction");
    };
    if !accounts.contains(&Pubkey::from_base58(&s.quote.out_mint)?.0) {
        return bad("output mint differs from the quote");
    }
    let want = [
        &s.in_raw.to_le_bytes()[..],
        &s.out_raw.to_le_bytes(),
        &s.slippage_bps.to_le_bytes(),
    ]
    .concat();
    if swap_args(&data) != Some(&want[..]) {
        return bad("amounts or slippage differ from the quote");
    }
    Ok(())
}

/// Top-level setup ixs (ATA create, SOL wrap, wSOL close) may only pay the user or ATAs this tx
/// creates for the user; any other System/Token ix is refused. With `tip` there must also be exactly
/// one Jito tip of at most that much.
fn funds_stay_with(tx: &Tx, user: &Pubkey, loaded: &[[u8; 32]], tip: Option<u32>) -> Result<()> {
    let bad = |m: &str| Err(reject("tx_verify_failed", m));
    // Jupiter leaves the create out when the wallet already has its wSOL account
    let mut owned = vec![user.0, wsol_account(user)?];
    for (a, data) in tx.ixs_of(ATA, loaded)? {
        // Create | CreateIdempotent: [payer, ata, wallet, mint, ..]
        if !matches!(data[..], [] | [0] | [1]) || a.get(2) != Some(&user.0) {
            return bad("ATA instruction not for the user");
        }
        owned.push(a[1]);
    }
    let to_user = |a: &[[u8; 32]], i: usize| a.get(i).is_some_and(|k| owned.contains(k));
    let mut tips = 0;
    for (a, data) in tx.ixs_of(SYSTEM, loaded)? {
        if tip.is_some_and(|max| jito::is_tip(&a, &data, loaded, max)) {
            tips += 1;
            continue;
        }
        if data.get(..4) != Some(&2u32.to_le_bytes()[..]) || !to_user(&a, 1) {
            return bad("System instruction other than a transfer to the user");
        }
    }
    if tips != usize::from(tip.is_some()) {
        return bad("expected exactly one Jito tip");
    }
    for program in [TOKEN, TOKEN_2022] {
        for (a, data) in tx.ixs_of(program, loaded)? {
            let ok = match data.first() {
                Some(17) => true,              // SyncNative
                Some(3 | 9) => to_user(&a, 1), // Transfer / CloseAccount: [src, dst, ..]
                Some(12) => to_user(&a, 2),    // TransferChecked: [src, mint, dst, ..]
                _ => false,
            };
            if !ok {
                return bad("Token instruction pays an account the user does not own");
            }
        }
    }
    Ok(())
}

/// The wallet's own wSOL token account.
fn wsol_account(user: &Pubkey) -> Result<[u8; 32]> {
    let [token, wsol, ata] = [TOKEN, WSOL, ATA].map(Pubkey::from_base58);
    let ata = desk_phoenix::tx::spk(&ata?);
    let seeds = [&user.0[..], &token?.0, &wsol?.0];
    Ok(solana_pubkey::Pubkey::find_program_address(&seeds, &ata)
        .0
        .to_bytes())
}

/// Lookup-table keys in runtime order: every table's writable entries, then the readonly ones.
fn alt_keys(lookups: &[Lookup], tables: &[Vec<u8>]) -> Result<Vec<[u8; 32]>> {
    let key = |t: &Vec<u8>, i: &u8| {
        let at = ALT_META + 32 * *i as usize;
        t.get(at..at + 32)
            .map(|k| k.try_into().unwrap())
            .ok_or_else(|| reject("tx_verify_failed", "lookup table entry missing"))
    };
    let pick = |f: fn(&Lookup) -> &Vec<u8>| {
        lookups
            .iter()
            .zip(tables)
            .flat_map(move |(l, t)| f(l).iter().map(move |i| key(t, i)))
    };
    pick(|l| &l.writable).chain(pick(|l| &l.readonly)).collect()
}

/// `mint` the owner gained in a confirmed tx (`getTransaction` json). SOL arrives unwrapped, so it
/// is read from lamports: the owner's (the fee payer by `check`: first account) and those of its
/// wSOL accounts, so wSOL that was there before and got unwrapped on the way isn't counted.
fn received(tx: &Value, owner: &str, mint: &str) -> Option<f64> {
    let meta = &tx["meta"];
    if mint == WSOL {
        let mut accounts = std::collections::BTreeSet::from([0]);
        for k in ["preTokenBalances", "postTokenBalances"] {
            let own = (meta[k].as_array().into_iter().flatten())
                .filter(|b| b["owner"] == owner && b["mint"] == WSOL);
            accounts.extend(own.filter_map(|b| b["accountIndex"].as_u64()));
        }
        let mut gained = meta["fee"].as_i64()? + jito::tip_paid(tx) as i64;
        for i in accounts {
            let lamports = |k: &str| meta[k][i as usize].as_i64();
            gained += lamports("postBalances")? - lamports("preBalances")?;
        }
        return Some(gained as f64 / 1e9).filter(|d| *d > 0.0);
    }
    let total = |k: &str| {
        meta[k].as_array().map(|a| {
            a.iter()
                .filter(|b| b["owner"] == owner && b["mint"] == mint)
                .filter_map(|b| {
                    b["uiTokenAmount"]["uiAmountString"]
                        .as_str()?
                        .parse::<f64>()
                        .ok()
                })
                .sum::<f64>()
        })
    };
    Some(total("postTokenBalances")? - total("preTokenBalances")?).filter(|d| *d > 0.0)
}

async fn jup(rb: reqwest::RequestBuilder) -> Result<Value> {
    let net = |e: reqwest::Error| Error::Network(e.without_url().to_string());
    let resp = rb
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(net)?;
    let status = resp.status().as_u16();
    let body = resp.text().await.map_err(net)?;
    let short = || body.chars().take(300).collect::<String>();
    match status {
        200..300 => serde_json::from_str(&body).map_err(|e| Error::Decode(e.to_string())),
        429 => Err(Error::RateLimited {
            retry_after_ms: 2_000,
        }),
        400..500 => Err(reject("jupiter", short())),
        _ => Err(Error::Http {
            status,
            body: short(),
        }),
    }
}

#[cfg(test)]
pub(crate) use pending::tests::{self as tests_rpc, rpc as fake_rpc};
#[cfg(test)]
mod surfpool;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const BONK: &str = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";
    const USER: [u8; 32] = [1; 32];
    const CAP: u64 = 100_000;

    fn pk(s: &str) -> [u8; 32] {
        Pubkey::from_base58(s).unwrap().0
    }

    /// Jupiter `/swap/v1/quote` response shape: $1 USDC → BONK.
    fn jup_quote() -> Value {
        json!({"inputMint": USDC_MINT, "inAmount": "1000000", "outputMint": BONK,
               "outAmount": "53510000000", "otherAmountThreshold": "53242450000",
               "swapMode": "ExactIn", "slippageBps": 50, "priceImpactPct": "0.0006",
               "routePlan": [{"swapInfo": {"label": "Scorch"}, "percent": 100}]})
    }

    pub(super) fn stored() -> Stored {
        parse_quote(
            jup_quote(),
            BONK,
            OrderSide::Buy,
            1_000_000,
            50,
            0.0000185,
            5,
            &USDC,
            1_000,
        )
        .unwrap()
    }

    fn req(side: OrderSide, size: Size) -> SpotQuoteRequest {
        SpotQuoteRequest {
            mint: BONK.into(),
            side,
            size,
            slippage_bps: 50,
            money: SpotMoney::Usdc,
            spend: None,
        }
    }

    #[test]
    fn plans_raw_input_amounts() {
        let usd = |v: i64| Size::Usd(v.into());
        let base = |v: i64| Size::Base(v.into());
        assert_eq!(
            plan(&req(OrderSide::Buy, usd(2)), 0.5, 5, &USDC).unwrap(),
            (USDC_MINT.into(), BONK.into(), 2_000_000)
        );
        assert_eq!(
            plan(&req(OrderSide::Buy, base(10)), 0.5, 5, &USDC)
                .unwrap()
                .2,
            5_000_000
        );
        let sell = plan(&req(OrderSide::Sell, usd(1)), 0.5, 5, &USDC).unwrap();
        assert_eq!(sell, (BONK.into(), USDC_MINT.into(), 200_000));
        assert!(plan(&req(OrderSide::Buy, usd(0)), 0.5, 5, &USDC).is_err());
    }

    #[test]
    fn parses_mocked_jupiter_quote() {
        let s = stored();
        let q = &s.quote;
        assert_eq!(
            (s.in_raw, s.out_raw, s.slippage_bps),
            (1_000_000, 53_510_000_000, 50)
        );
        assert_eq!((q.in_mint.as_str(), q.out_mint.as_str()), (USDC_MINT, BONK));
        assert_eq!((q.in_amount, q.out_amount), (1.0, 535_100.0));
        assert!((q.cost_usd - (1.0 - 535_100.0 * 0.0000185)).abs() < 1e-9);
        assert_eq!(q.route_label, "Scorch");
        assert_eq!(q.expires_at, 1_030);
        let mut lax = jup_quote();
        lax["otherAmountThreshold"] = "1".into();
        assert!(parse_quote(lax, BONK, OrderSide::Buy, 1_000_000, 50, 1.0, 5, &USDC, 0).is_err());
        assert!(
            parse_quote(
                jup_quote(),
                BONK,
                OrderSide::Sell,
                1_000_000,
                50,
                1.0,
                5,
                &USDC,
                0
            )
            .is_err()
        );
        assert!(
            parse_quote(
                jup_quote(),
                BONK,
                OrderSide::Buy,
                999_999,
                50,
                1.0,
                5,
                &USDC,
                0
            )
            .is_err()
        );
    }

    const SOL: Money = Money {
        mint: WSOL,
        decimals: 9,
        usd: 200.0,
    };

    /// 0.5 SOL ($200) → BONK at $0.00002.
    fn sol_buy() -> Stored {
        let raw = json!({"inputMint": WSOL, "inAmount": "500000000", "outputMint": BONK,
            "outAmount": "490000000000", "otherAmountThreshold": "487550000000",
            "swapMode": "ExactIn", "slippageBps": 50, "routePlan": []});
        let r = parse_quote(
            raw,
            BONK,
            OrderSide::Buy,
            500_000_000,
            50,
            0.00002,
            5,
            &SOL,
            0,
        );
        r.unwrap()
    }

    #[test]
    fn sol_pays_exactly_what_was_typed_and_counts_in_usd() {
        let mut r = req(OrderSide::Buy, Size::Usd(50.into()));
        r.money = SpotMoney::Sol;
        validate(&r).unwrap();
        assert_eq!(
            plan(&r, 0.00002, 5, &SOL).unwrap().2,
            250_000_000,
            "$50 at $200"
        );
        r.spend = Some("0.123456789".parse().unwrap());
        assert_eq!(
            plan(&r, 0.00002, 5, &SOL).unwrap(),
            (WSOL.into(), BONK.into(), 123_456_789)
        );
        r.spend = Some("-1".parse().unwrap());
        assert!(plan(&r, 0.00002, 5, &SOL).is_err());
        r.mint = WSOL.into();
        assert!(validate(&r).is_err(), "SOL for SOL");

        let q = sol_buy().quote;
        assert_eq!((q.in_amount, q.in_usd), (0.5, 100.0));
        assert!((q.cost_usd - 2.0).abs() < 1e-9);
        assert_eq!(bought(&q), Some(BONK));
        let of = |a: &str, b: &str| {
            let q = SpotQuote {
                in_mint: a.into(),
                out_mint: b.into(),
                ..q.clone()
            };
            bought(&q).map(str::to_owned)
        };
        assert_eq!(of(BONK, WSOL), None);
        assert_eq!(of(WSOL, USDC_MINT), None);
        assert_eq!(of(USDC_MINT, WSOL).as_deref(), Some(WSOL));
    }

    #[test]
    fn a_sol_buy_leaves_sol_for_fees_and_rent() {
        keeps_reserve(511_000_000, 500_000_000, 1_000_000).unwrap();
        assert!(keeps_reserve(510_999_999, 500_000_000, 1_000_000).is_err());
        assert!(keeps_reserve(u64::MAX - 1, u64::MAX, 1).is_err());
    }

    /// Jupiter leaves out the create ix when the wallet already has a wSOL account.
    #[test]
    fn wrapping_into_the_wallets_own_wsol_account_is_allowed() {
        let s = stored();
        let own = wsol_account(&Pubkey(USER)).unwrap();
        let wrap = [2u32.to_le_bytes(), [0; 4]].concat();
        for (to, ok) in [(own, true), ([5; 32], false)] {
            let keys = [USER, pk(JUP6), pk(BONK), pk(TOKEN), to, pk(SYSTEM)];
            let ixs = [
                (5, vec![0, 4], wrap.clone()),
                (3, vec![4], vec![17]),
                (1, vec![0, 2, 3], route_data(&s)),
                (3, vec![4, 0, 0], vec![9]),
            ];
            let r = check(&build(&keys, &ixs, &[]), &Pubkey(USER), &[], &s, CAP, None);
            assert_eq!(r.is_ok(), ok, "{r:?}");
        }
    }

    #[test]
    fn quotes_are_single_use_and_expire() {
        let insert = |s: Stored| {
            let id = s.quote.quote_id.clone();
            QUOTES.lock().unwrap().insert(id.clone(), s);
            id
        };
        let id = insert(stored());
        assert!(take(&id, 1_029).is_ok());
        let code = |r: Result<Stored>| match r {
            Err(Error::Rejected { code, .. }) => code,
            _ => panic!("expected rejection"),
        };
        assert_eq!(code(take(&id, 1_000)), "quote_expired");
        let id = insert(stored());
        assert_eq!(code(take(&id, 1_030)), "quote_expired");
    }

    /// One-signer v0 tx; `ixs` = (program index, account indexes, data); `alt` = readonly
    /// indexes loaded from one lookup table.
    fn build(keys: &[[u8; 32]], ixs: &[(u8, Vec<u8>, Vec<u8>)], alt: &[u8]) -> Tx {
        let mut m = vec![0x80, 1, 0, 0, keys.len() as u8];
        keys.iter().for_each(|k| m.extend_from_slice(k));
        m.extend_from_slice(&[7; 32]);
        m.push(ixs.len() as u8);
        for (p, accounts, data) in ixs {
            m.extend([*p, accounts.len() as u8]);
            m.extend(accounts);
            m.push(data.len() as u8);
            m.extend(data);
        }
        if alt.is_empty() {
            m.push(0);
        } else {
            m.push(1);
            m.extend_from_slice(&[9; 32]);
            m.extend([0, alt.len() as u8]);
            m.extend(alt);
        }
        Tx {
            signatures: vec![[0; 64]],
            message: m,
        }
    }

    fn route_data(s: &Stored) -> Vec<u8> {
        let mut d = vec![0xe5, 0x17, 0xcb, 0x97, 0x7a, 0xe3, 0xad, 0x2a, 1, 0, 0, 0];
        d.extend(s.in_raw.to_le_bytes());
        d.extend(s.out_raw.to_le_bytes());
        d.extend(s.slippage_bps.to_le_bytes());
        d.push(0);
        d
    }

    /// Valid swap: [user, JUP6, BONK, Token, ata, stranger, extra...]; Jupiter ix pays into BONK.
    fn swap_tx(
        payer: [u8; 32],
        out_mint: &str,
        extra: &[([u8; 32], Vec<u8>, Vec<u8>)],
        alt: &[u8],
    ) -> Tx {
        let s = stored();
        let mut keys = vec![payer, pk(JUP6), pk(out_mint), pk(TOKEN), [8; 32], [6; 32]];
        let mut ixs = vec![(1, vec![0, 2, 3], route_data(&s))];
        for (prog, accounts, data) in extra {
            keys.push(*prog);
            ixs.push((keys.len() as u8 - 1, accounts.clone(), data.clone()));
        }
        build(&keys, &ixs, alt)
    }

    fn rejection(tx: &Tx, loaded: &[[u8; 32]]) -> String {
        check(tx, &Pubkey(USER), loaded, &stored(), CAP, None)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn check_accepts_quoted_swap() {
        check(
            &swap_tx(USER, BONK, &[], &[]),
            &Pubkey(USER),
            &[],
            &stored(),
            CAP,
            None,
        )
        .unwrap();
    }

    #[test]
    fn check_rejects_tampered_txs() {
        assert!(rejection(&swap_tx([2; 32], BONK, &[], &[]), &[]).contains("fee payer"));
        let evil = ([5; 32], vec![0], vec![]);
        assert!(rejection(&swap_tx(USER, BONK, &[evil], &[]), &[]).contains("unexpected program"));
        let set_authority = (pk(TOKEN), vec![0], vec![6, 2, 1]);
        assert!(
            rejection(&swap_tx(USER, BONK, &[set_authority], &[]), &[]).contains("SetAuthority")
        );
        assert!(rejection(&swap_tx(USER, USDC_MINT, &[], &[]), &[]).contains("output mint"));
        let mut s = stored();
        s.out_raw += 1;
        let e = check(
            &swap_tx(USER, BONK, &[], &[]),
            &Pubkey(USER),
            &[],
            &s,
            CAP,
            None,
        )
        .unwrap_err();
        assert!(e.to_string().contains("amounts or slippage differ"));
    }

    /// Keys: 0 user, 2 BONK, 3 Token, 4 user's ATA (once created), 5 stranger.
    #[test]
    fn check_keeps_funds_with_user() {
        let ok = |extra: &[_]| {
            check(
                &swap_tx(USER, BONK, extra, &[]),
                &Pubkey(USER),
                &[],
                &stored(),
                CAP,
                None,
            )
        };
        let create_ata = |wallet: u8| (pk(ATA), vec![0, 4, wallet, 2], vec![1]);
        let sol = |to: u8| {
            (
                pk(SYSTEM),
                vec![0, to],
                [2u32.to_le_bytes(), [0; 4]].concat(),
            )
        };
        let token = |data: u8, accounts: Vec<u8>| (pk(TOKEN), accounts, vec![data, 0]);
        ok(&[
            create_ata(0),
            sol(4),
            token(17, vec![4]),
            token(9, vec![4, 0, 0]),
        ])
        .unwrap();
        ok(&[
            (pk(ATA), vec![0, 4, 0, 2], vec![0]),
            token(3, vec![0, 4, 0]),
            token(12, vec![0, 2, 4, 0]),
        ])
        .unwrap();
        for evil in [
            vec![sol(5)],
            vec![sol(4)], // ATA not created for the user in this tx
            vec![create_ata(5), sol(4)],
            vec![create_ata(0), token(3, vec![4, 5, 0])],
            vec![create_ata(0), token(12, vec![4, 2, 5, 0])],
            vec![create_ata(0), token(9, vec![4, 5, 0])],
            vec![token(8, vec![4, 2, 0])],               // Burn
            vec![(pk(SYSTEM), vec![0, 5], vec![0; 12])], // CreateAccount funding a stranger
        ] {
            assert!(ok(&evil).is_err(), "{evil:?}");
        }
    }

    /// Keys as in `swap_tx`, the tip account last.
    #[test]
    fn the_tip_is_allowed_only_with_protection_on_and_then_required() {
        let s = stored();
        let jito = pk("96gYZGLnJYVFmbjzopPSU6QiEV5fGqZNyN9nmNhvrZU5");
        let run = |tips: &[u64], to: [u8; 32], tip| {
            let keys = [USER, pk(JUP6), pk(BONK), pk(TOKEN), pk(SYSTEM), to];
            let mut ixs = vec![(1, vec![0, 2, 3], route_data(&s))];
            for n in tips {
                let pay = [&2u32.to_le_bytes()[..], &n.to_le_bytes()].concat();
                ixs.push((4, vec![0, 5], pay));
            }
            check(&build(&keys, &ixs, &[]), &Pubkey(USER), &[], &s, 0, tip)
        };
        run(&[5_000], jito, Some(5_000)).unwrap();
        for (tips, to, tip) in [
            (&[5_000][..], jito, None),
            (&[], jito, Some(5_000)),
            (&[5_001], jito, Some(5_000)),
            (&[2_000, 2_000], jito, Some(5_000)),
            (&[5_000], [6; 32], Some(5_000)),
        ] {
            assert!(run(tips, to, tip).is_err(), "{tips:?} {tip:?}");
        }
    }

    #[test]
    fn check_resolves_programs_via_lookup_table() {
        let s = stored();
        // ix program = index 2 = first key loaded from the table
        let tx = build(&[USER, pk(BONK)], &[(2, vec![0, 1], route_data(&s))], &[4]);
        let mut table = vec![0; ALT_META + 5 * 32];
        table[ALT_META + 4 * 32..].copy_from_slice(&pk(JUP6));
        let loaded = alt_keys(&tx.lookups().unwrap(), &[table.clone()]).unwrap();
        check(&tx, &Pubkey(USER), &loaded, &s, CAP, None).unwrap();
        table[ALT_META + 4 * 32..].copy_from_slice(&[5; 32]);
        let loaded = alt_keys(&tx.lookups().unwrap(), &[table]).unwrap();
        assert!(rejection(&tx, &loaded).contains("unexpected program"));
        assert!(alt_keys(&tx.lookups().unwrap(), &[vec![]]).is_err());
    }

    #[test]
    fn reads_received_tokens() {
        let bal = |amt: &str| json!({"owner": "me", "mint": BONK, "uiTokenAmount": {"uiAmountString": amt}});
        let tx =
            json!({"meta": {"preTokenBalances": [bal("1")], "postTokenBalances": [bal("3.5")]}});
        assert_eq!(received(&tx, "me", BONK), Some(2.5));
        assert_eq!(received(&tx, "you", BONK), None);
    }

    /// 0.5 SOL bought, 25,000 lamports of fees: no wSOL shows in the token balances.
    #[test]
    fn bought_sol_is_read_from_the_owners_lamports() {
        let tx = json!({"meta": {"fee": 25_000, "preBalances": [1_000_000_000, 1], "postBalances": [1_499_975_000, 1],
            "preTokenBalances": [], "postTokenBalances": []}});
        assert_eq!(received(&tx, "me", WSOL), Some(0.5));
    }

    /// The wallet had 0.2 wSOL. Selling for 0.5 SOL closes that account: 0.70204 SOL arrives in
    /// the wallet, of which 0.5 is the sale.
    #[test]
    fn wsol_unwrapped_on_the_way_is_not_counted_as_bought() {
        let tx = json!({"meta": {"fee": 5_000,
            "preBalances": [1_000_000_000, 202_039_280], "postBalances": [1_702_034_280, 0],
            "preTokenBalances": [{"accountIndex": 1, "owner": "me", "mint": WSOL}],
            "postTokenBalances": []}});
        assert_eq!(received(&tx, "me", WSOL), Some(0.5));
    }

    #[test]
    fn wallet_tokens_leave_out_usdc_nfts_and_made_up_prices() {
        let account = |mint: &str, amount: &str, decimals: u8| {
            json!({"account": {"data": {"parsed": {"info": {"mint": mint,
                "tokenAmount": {"uiAmountString": amount, "decimals": decimals}}}}}})
        };
        let reply = |accounts: Vec<Value>| json!({ "value": accounts });
        let held = held_tokens(&[
            reply(vec![
                account(BONK, "2", 5),
                account(USDC_MINT, "9", 6),
                account("nft", "1", 0),
                account("empty", "0", 6),
            ]),
            reply(vec![account(BONK, "1.5", 5)]),
        ]);
        assert_eq!(held.unwrap(), [(BONK.to_string(), 3.5)]);
        assert!(held_tokens(&[json!({})]).is_err());
        let px = json!({"usdPrice": 2.0, "liquidity": 100.0});
        assert_eq!(token_usd(&px, 3.0), Some(6.0));
        assert_eq!(token_usd(&px, 1e9), None);
        assert_eq!(token_usd(&json!({}), 1.0), None);
    }

    #[test]
    fn requests_outside_the_limits_are_refused() {
        let with = |mint: &str, slippage_bps| SpotQuoteRequest {
            mint: mint.into(),
            slippage_bps,
            ..req(OrderSide::Buy, Size::Usd(1.into()))
        };
        assert!(validate(&with(BONK, 1)).is_ok());
        assert!(validate(&with(BONK, MAX_SLIPPAGE_BPS)).is_ok());
        assert!(validate(&with(BONK, 0)).is_err());
        assert!(validate(&with(BONK, MAX_SLIPPAGE_BPS + 1)).is_err());
        assert!(validate(&with("BONK", 50)).is_err());
        assert!(validate(&with(USDC_MINT, 50)).is_err());

        let fee = |level, max_lamports| PriorityFee {
            level,
            max_lamports,
        };
        assert_eq!(fee(PriorityLevel::Off, u32::MAX).cap().unwrap(), 0);
        assert_eq!(fee(PriorityLevel::Fast, 7).cap().unwrap(), 7);
        assert!(fee(PriorityLevel::Auto, 0).cap().is_err());
        assert!(
            fee(PriorityLevel::Fast, MAX_PRIORITY_LAMPORTS + 1)
                .cap()
                .is_err()
        );
        assert_eq!(fee(PriorityLevel::Off, 9).request(), json!(0));
        assert_eq!(
            fee(PriorityLevel::Fast, 1_000).request(),
            json!({"priorityLevelWithMaxLamports": {"maxLamports": 990, "priorityLevel": "veryHigh"}})
        );
    }

    #[test]
    fn quote_with_other_slippage_is_refused() {
        let parse = |asked| {
            parse_quote(
                jup_quote(),
                BONK,
                OrderSide::Buy,
                1_000_000,
                asked,
                1.0,
                5,
                &USDC,
                0,
            )
        };
        assert!(parse(50).is_ok());
        assert!(parse(49).is_err());
        assert!(parse(100).is_err());
    }

    #[test]
    fn sells_exact_balances() {
        let sell = |amount: &str, decimals| {
            let size = Size::Base(amount.parse().unwrap());
            plan(&req(OrderSide::Sell, size), 0.5, decimals, &USDC).map(|p| p.2)
        };
        // above 2^53, where f64 would round
        assert_eq!(
            sell("12345678901234.56789", 5).unwrap(),
            1_234_567_890_123_456_789
        );
        assert_eq!(sell("0.0000019", 6).unwrap(), 1);
        assert!(sell("0.0000009", 6).is_err());
        assert!(sell("-1", 6).is_err());
        assert!(sell("99999999999999999999", 6).is_err());
        assert!(sell("1", 77).is_err());
    }

    fn budget(data: &[u8]) -> ([u8; 32], Vec<u8>, Vec<u8>) {
        (pk(COMPUTE_BUDGET), vec![], data.to_vec())
    }
    fn units(n: u32) -> ([u8; 32], Vec<u8>, Vec<u8>) {
        budget(&[&[2][..], &n.to_le_bytes()].concat())
    }
    fn unit_price(n: u64) -> ([u8; 32], Vec<u8>, Vec<u8>) {
        budget(&[&[3][..], &n.to_le_bytes()].concat())
    }

    #[test]
    fn check_enforces_the_priority_fee_cap() {
        let run = |ixs: &[_], cap| {
            let tx = swap_tx(USER, BONK, ixs, &[]);
            check(&tx, &Pubkey(USER), &[], &stored(), cap, None)
        };
        // 200k units × 0.5 lamport = exactly the cap
        run(&[units(200_000), unit_price(500_000)], CAP).unwrap();
        run(&[units(200_000)], 0).unwrap();
        run(&[units(200_000), unit_price(0)], 0).unwrap();
        for (ixs, cap) in [
            (vec![units(200_000), unit_price(500_001)], CAP), // rounds up to cap + 1
            (vec![units(200_000), unit_price(1)], 0),         // fee off
            (vec![units(1_400_000), unit_price(u64::MAX)], CAP),
            (vec![unit_price(500_000)], CAP), // no limit: counted as 1.4M units
        ] {
            let e = run(&ixs, cap).unwrap_err().to_string();
            assert!(e.contains("priority fee"), "{e}");
        }
        for odd in [
            vec![units(1), units(1)],
            vec![unit_price(1), unit_price(1)],
            vec![budget(&[0, 1, 0, 0, 0, 1, 0, 0, 0])], // deprecated RequestUnits: extra fee
            vec![budget(&[3, 1])],
            vec![budget(&[])],
        ] {
            let e = run(&odd, u64::MAX).unwrap_err().to_string();
            assert!(e.contains("compute budget"), "{e}");
        }
    }

    #[test]
    fn token_balances_read_every_account_or_fail() {
        let row = |mint: &str, amount: &str| {
            json!({"account": {"data": {"parsed": {"info":
                {"mint": mint, "tokenAmount": {"uiAmountString": amount}}}}}})
        };
        let r = json!({"value": [row(BONK, "1.5"), row(WSOL, "2")]});
        let got = token_balances(&r).unwrap();
        assert_eq!(got, [(BONK.to_owned(), 1.5), (WSOL.to_owned(), 2.0)]);
        assert!(token_balances(&json!({"value": [row(BONK, "x")]})).is_err());
        assert!(token_balances(&json!({})).is_err());
    }

    #[test]
    fn check_reads_amounts_where_the_route_puts_them() {
        let s = stored();
        let args = |slippage: u16| {
            [
                &s.in_raw.to_le_bytes()[..],
                &s.out_raw.to_le_bytes(),
                &slippage.to_le_bytes(),
            ]
            .concat()
        };
        let run = |data: Vec<u8>| {
            let tx = build(&[USER, pk(JUP6), pk(BONK)], &[(1, vec![0, 2], data)], &[]);
            check(&tx, &Pubkey(USER), &[], &s, CAP, None)
        };
        let v1 = [0xc1, 0x20, 0x9b, 0x33, 0x41, 0xd6, 0x9c, 0x81];
        let v2 = [0xbb, 0x64, 0xfa, 0xcc, 0x31, 0xc4, 0xaf, 0x14];
        let shared_v2 = [0xd1, 0x98, 0x53, 0x93, 0x7c, 0xfe, 0xd8, 0xe9];
        run([&v1[..], &[7, 1, 0], &args(50), &[0]].concat()).unwrap();
        run([&v2[..], &args(50), &[0; 8]].concat()).unwrap();
        run([&shared_v2[..], &[7], &args(50), &[0; 8]].concat()).unwrap();
        for bad in [
            // wider slippage than chosen, with the right numbers planted elsewhere in the ix
            [&v2[..], &args(2_000), &[0; 4], &args(50)].concat(),
            [&v1[..], &args(50), &args(2_000), &[0]].concat(),
            [&shared_v2[..], &[7], &args(51), &[0; 8]].concat(),
            // exact_out_route: same shape, different meaning
            [
                &[0xd0, 0x33, 0xef, 0x97, 0x7b, 0x2b, 0xed, 0x5c][..],
                &args(50),
                &[0],
            ]
            .concat(),
            v2.to_vec(),
            v1.to_vec(),
        ] {
            let e = run(bad).unwrap_err().to_string();
            assert!(e.contains("amounts or slippage"), "{e}");
        }
    }

    #[test]
    fn freezable_or_unreadable_mints_are_refused() {
        let mut mint = vec![0; 82];
        check_not_freezable(Some(&mint)).unwrap();
        mint[46] = 1;
        assert!(check_not_freezable(Some(&mint)).is_err());
        assert!(check_not_freezable(Some(&[0; 40])).is_err());
        assert!(check_not_freezable(None).is_err());
    }

    #[test]
    fn balance_is_the_associated_account_only() {
        let (owner, mint) = (Pubkey(USER), Pubkey::from_base58(BONK).unwrap());
        // computed outside this crate
        let ata = "Gt2peoZHcqZCbj1v6xazX9j1MLBNvgexY5AyrLiF3gip";
        let account = |pubkey: &str, amount: &str| {
            json!({"pubkey": pubkey, "account": {"owner": TOKEN, "data": {"parsed": {"info":
                {"tokenAmount": {"uiAmountString": amount, "decimals": 5}}}}}})
        };
        let r = json!({"value": [account("other", "9"), account(ata, "1.5")]});
        let b = ata_balance(&r, &owner, &mint).unwrap();
        assert_eq!((b.amount.as_str(), b.decimals), ("1.5", 5));
        let none = ata_balance(&json!({"value": []}), &owner, &mint).unwrap();
        assert_eq!(none.amount, "0");
        assert!(ata_balance(&json!({}), &owner, &mint).is_err());
    }
}
