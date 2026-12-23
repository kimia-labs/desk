//! Slice 12 (#71): Jupiter spot quotes and swaps. Quotes live only here (id → quote), single use.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use desk_jup_predict::USDC_MINT;
use desk_jup_predict::tx::{Lookup, Tx, VerifyPolicy};
use desk_model::{
    Book, Candle, Error, Event, Market, OrderKind, OrderRequest, OrderResult, OrderSide,
    OrderStatus, Pubkey, Result, SignPurpose, Signer, Size, SpotQuote, SpotQuoteRequest,
    Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use desk_phoenix::tx::{Landed, Rpc, send_and_confirm};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::app::App;

const JUP: &str = "https://api.jup.ag/swap/v1";
const PRICE: &str = "https://api.jup.ag/price/v3";
const JUP6: &str = "JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4";
const USDC_DECIMALS: i32 = 6;
const QUOTE_TTL_S: i64 = 30;
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(90);
/// Address lookup table header; keys follow.
const ALT_META: usize = 56;
const SYSTEM: &str = "11111111111111111111111111111111";
const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const TOKEN_2022: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
const ATA: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";

/// User is the only signer; Jupiter v6 plus the setup programs its swap txs add.
const SWAP_POLICY: VerifyPolicy = VerifyPolicy {
    cosigners: &[],
    programs: &[
        JUP6,
        "ComputeBudget111111111111111111111111111111",
        SYSTEM,
        TOKEN,
        TOKEN_2022,
        ATA,
    ],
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

fn reject(code: &str, message: impl Into<String>) -> Error {
    Error::Rejected {
        code: code.into(),
        message: message.into(),
    }
}

fn now_s() -> i64 {
    crate::app::unix_ms() / 1000
}

pub async fn quote(req: SpotQuoteRequest) -> Result<SpotQuote> {
    let px = &jup(HTTP.get(PRICE).query(&[("ids", &req.mint)])).await?[&req.mint];
    let (Some(usd), Some(decimals)) = (px["usdPrice"].as_f64(), px["decimals"].as_i64()) else {
        return Err(reject("no_price", "Jupiter has no price for this token"));
    };
    let (in_mint, out_mint, amount) = plan(&req, usd, decimals as i32)?;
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
        usd,
        decimals as i32,
        now_s(),
    )?;
    let q = stored.quote.clone();
    let mut quotes = QUOTES.lock().unwrap_or_else(|e| e.into_inner());
    quotes.retain(|_, s| s.quote.expires_at > now_s());
    quotes.insert(q.quote_id.clone(), stored);
    Ok(q)
}

/// (input mint, output mint, raw input amount). Buys spend USDC, sells spend the token.
fn plan(req: &SpotQuoteRequest, usd_px: f64, decimals: i32) -> Result<(String, String, u64)> {
    let (Size::Base(v) | Size::Usd(v)) = &req.size;
    let v: f64 = v.to_string().parse().unwrap_or(0.0);
    let usd = matches!(req.size, Size::Usd(_));
    let (in_mint, out_mint, amount) = match req.side {
        OrderSide::Buy => (
            USDC_MINT,
            req.mint.as_str(),
            if usd { v } else { v * usd_px },
        ),
        OrderSide::Sell => (
            req.mint.as_str(),
            USDC_MINT,
            if usd { v / usd_px } else { v },
        ),
    };
    let dec = if in_mint == USDC_MINT {
        USDC_DECIMALS
    } else {
        decimals
    };
    let raw = (amount * 10f64.powi(dec)).floor();
    if !(raw >= 1.0 && raw < u64::MAX as f64) {
        return Err(reject("size_invalid", "size too small or invalid"));
    }
    Ok((in_mint.into(), out_mint.into(), raw as u64))
}

fn parse_quote(
    raw: Value,
    mint: &str,
    side: OrderSide,
    amount: u64,
    usd_px: f64,
    decimals: i32,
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
        (USDC_MINT, mint)
    } else {
        (mint, USDC_MINT)
    };
    if raw["inputMint"] != in_mint
        || raw["outputMint"] != out_mint
        || raw["swapMode"] != "ExactIn"
        || in_raw != amount
        || out_raw == 0
        || slippage_bps > 10_000
        // the tx binds outAmount + slippage; the threshold must be what they imply
        || (min_out as u128) < out_raw as u128 * (10_000 - slippage_bps as u128) / 10_000
    {
        return Err(reject(
            "quote_mismatch",
            "Jupiter quote differs from the request",
        ));
    }
    let ui =
        |n: u64, usdc: bool| n as f64 / 10f64.powi(if usdc { USDC_DECIMALS } else { decimals });
    let (in_amount, out_amount) = (ui(in_raw, buy), ui(out_raw, !buy));
    let (in_usd, out_usd) = if buy {
        (in_amount, out_amount * usd_px)
    } else {
        (in_amount * usd_px, out_amount)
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

fn take(id: &str, now: i64) -> Result<Stored> {
    let s = QUOTES.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    s.filter(|s| s.quote.expires_at > now)
        .ok_or_else(|| reject("quote_expired", "quote expired or already used"))
}

pub async fn swap(app: &App, quote_id: &str) -> Result<OrderResult> {
    let signer = app.signer(desk_signer::MAIN).await?;
    execute(&Rpc::new(&crate::rpc_url()), &signer, quote_id).await
}

/// Jupiter's swap tx for `s`, its last valid block height and its lookup-table keys.
async fn build_swap(rpc: &Rpc, user: &Pubkey, s: &Stored) -> Result<(Tx, u64, Vec<[u8; 32]>)> {
    let built = jup(HTTP.post(format!("{JUP}/swap")).json(&json!({
        "quoteResponse": s.raw,
        "userPublicKey": user.to_string(),
        "wrapAndUnwrapSol": true,
        "dynamicComputeUnitLimit": true,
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

async fn execute(rpc: &Rpc, signer: &dyn Signer, quote_id: &str) -> Result<OrderResult> {
    let stored = take(quote_id, now_s())?;
    let user = signer.pubkey();
    let (mut tx, last_valid, loaded) = build_swap(rpc, &user, &stored).await?;
    check(&tx, &user, &loaded, &stored)?;
    if let (Some(e), _, logs) = rpc.simulate(&tx.to_bytes()).await? {
        tracing::debug!(?logs, "spot swap simulation failed");
        return Err(reject("simulation_failed", e.to_string()));
    }
    let sig = tx.sign_user(signer, SignPurpose::Trade).await?.to_base58();
    match send_and_confirm(rpc, &tx.to_bytes(), &sig, last_valid, CONFIRM_TIMEOUT).await? {
        Landed::Ok => {}
        Landed::Failed(e) => return Err(reject("swap_failed", format!("{sig}: {e}"))),
        Landed::Expired => return Err(reject("expired", format!("{sig} never landed"))),
    }
    let q = &stored.quote;
    let got = rpc
        .transaction(&sig)
        .await
        .ok()
        .and_then(|t| received(&t, &user.to_string(), &q.out_mint))
        .unwrap_or(q.out_amount);
    let buy = q.in_mint == USDC_MINT;
    let filled_size = if buy { got } else { q.in_amount };
    Ok(OrderResult {
        client_id: q.quote_id.clone(),
        venue_order_id: None,
        status: OrderStatus::Filled,
        filled_size,
        avg_price: Some(if buy { q.in_amount } else { got } / filled_size),
        tx_signature: Some(sig),
        message: None,
    })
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
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(data_only())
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
        })
        .await?;
        match execute(&self.rpc, signer, &q.quote_id).await {
            Ok(r) => Ok(OrderResult {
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
    /// shortcut: never re-checks the signature, so the pair goes Unhedged for the user to check;
    /// look it up on-chain if swaps time out often.
    async fn order_status(&self, _: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let u = self.unknown.lock().unwrap_or_else(|e| e.into_inner());
        let why = u.get(client_id).map_or("no swap on record", String::as_str);
        Err(Error::Unknown(format!("swap {why}; check the wallet")))
    }
}

/// Signer/program policy, then the one Jupiter ix must pay into the quoted output mint with
/// the quoted `inAmount ‖ outAmount ‖ slippageBps` (contiguous in every route variant).
fn check(tx: &Tx, user: &Pubkey, loaded: &[[u8; 32]], s: &Stored) -> Result<()> {
    tx.verify(user, &SWAP_POLICY, loaded)?;
    let bad = |m: &str| Err(reject("tx_verify_failed", m));
    funds_stay_with(tx, user, loaded)?;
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
    if !data.windows(want.len()).any(|w| w == want) {
        return bad("amounts differ from the quote");
    }
    Ok(())
}

/// Top-level setup ixs (ATA create, SOL wrap, wSOL close) may only pay the user or ATAs this tx
/// creates for the user; any other System/Token ix is refused.
fn funds_stay_with(tx: &Tx, user: &Pubkey, loaded: &[[u8; 32]]) -> Result<()> {
    let bad = |m: &str| Err(reject("tx_verify_failed", m));
    let mut owned = vec![user.0];
    for (a, data) in tx.ixs_of(ATA, loaded)? {
        // Create | CreateIdempotent: [payer, ata, wallet, mint, ..]
        if !matches!(data[..], [] | [0] | [1]) || a.get(2) != Some(&user.0) {
            return bad("ATA instruction not for the user");
        }
        owned.push(a[1]);
    }
    let to_user = |a: &[[u8; 32]], i: usize| a.get(i).is_some_and(|k| owned.contains(k));
    for (a, data) in tx.ixs_of(SYSTEM, loaded)? {
        if data.get(..4) != Some(&2u32.to_le_bytes()[..]) || !to_user(&a, 1) {
            return bad("System instruction other than a transfer to the user");
        }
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

/// Tokens of `mint` the owner gained in a confirmed tx (`getTransaction` json).
fn received(tx: &Value, owner: &str, mint: &str) -> Option<f64> {
    let total = |k: &str| {
        tx["meta"][k].as_array().map(|a| {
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
mod surfpool;

#[cfg(test)]
mod tests {
    use super::*;

    const BONK: &str = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";
    const USER: [u8; 32] = [1; 32];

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

    fn stored() -> Stored {
        parse_quote(
            jup_quote(),
            BONK,
            OrderSide::Buy,
            1_000_000,
            0.0000185,
            5,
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
        }
    }

    #[test]
    fn plans_raw_input_amounts() {
        let usd = |v: i64| Size::Usd(v.into());
        let base = |v: i64| Size::Base(v.into());
        assert_eq!(
            plan(&req(OrderSide::Buy, usd(2)), 0.5, 5).unwrap(),
            (USDC_MINT.into(), BONK.into(), 2_000_000)
        );
        assert_eq!(
            plan(&req(OrderSide::Buy, base(10)), 0.5, 5).unwrap().2,
            5_000_000
        );
        let sell = plan(&req(OrderSide::Sell, usd(1)), 0.5, 5).unwrap();
        assert_eq!(sell, (BONK.into(), USDC_MINT.into(), 200_000));
        assert!(plan(&req(OrderSide::Buy, usd(0)), 0.5, 5).is_err());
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
        assert!(parse_quote(lax, BONK, OrderSide::Buy, 1_000_000, 1.0, 5, 0).is_err());
        assert!(parse_quote(jup_quote(), BONK, OrderSide::Sell, 1_000_000, 1.0, 5, 0).is_err());
        assert!(parse_quote(jup_quote(), BONK, OrderSide::Buy, 999_999, 1.0, 5, 0).is_err());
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
        let mut d = vec![0xe5, 0x17, 0xcb, 0x97, 1, 0, 0, 0];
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
        check(tx, &Pubkey(USER), loaded, &stored())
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
        let e = check(&swap_tx(USER, BONK, &[], &[]), &Pubkey(USER), &[], &s).unwrap_err();
        assert!(e.to_string().contains("amounts differ"));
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

    #[test]
    fn check_resolves_programs_via_lookup_table() {
        let s = stored();
        // ix program = index 2 = first key loaded from the table
        let tx = build(&[USER, pk(BONK)], &[(2, vec![0, 1], route_data(&s))], &[4]);
        let mut table = vec![0; ALT_META + 5 * 32];
        table[ALT_META + 4 * 32..].copy_from_slice(&pk(JUP6));
        let loaded = alt_keys(&tx.lookups().unwrap(), &[table.clone()]).unwrap();
        check(&tx, &Pubkey(USER), &loaded, &s).unwrap();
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
}
