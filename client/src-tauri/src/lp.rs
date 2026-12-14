//! Slice 23 (#85): Orca Whirlpool positions of the connected wallet, read from RPC.
//! Raydium CLMM and Meteora DLMM are not read.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desk_model::{Error, LpPosition, LpProtocol, Result};
use desk_phoenix::tx::Rpc;
use serde_json::{Value, json};
use solana_pubkey::Pubkey;

use crate::app::App;

const WHIRLPOOL: &str = "whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc";
const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const TOKEN_2022: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
const PRICE: &str = "https://api.jup.ag/price/v3";
const POSITION_LEN: usize = 216;
const POOL_LEN: usize = 653;
const FIXED_TICK_ARRAY_LEN: usize = 9988;
const TICKS_PER_ARRAY: i32 = 88;
const TICK_LEN: usize = 113;
const MINT_DECIMALS_AT: usize = 44;
const Q64: f64 = 18_446_744_073_709_551_616.0;

struct Position {
    whirlpool: Pubkey,
    liquidity: u128,
    lower: i32,
    upper: i32,
    checkpoint: [u128; 2],
    owed: [u64; 2],
}

struct Pool {
    tick_spacing: u16,
    sqrt_price: u128,
    tick: i32,
    mints: [Pubkey; 2],
    fee_growth: [u128; 2],
}

/// Decimals and USD price (`None` when Jupiter has none) of one pool token.
#[derive(Clone, Copy)]
struct Token {
    decimals: u8,
    usd: Option<f64>,
}

pub async fn positions(app: &App) -> Result<Vec<LpPosition>> {
    let Some(owner) = app.wallet_status().pubkey else {
        return Ok(vec![]);
    };
    read(&Rpc::new(&crate::rpc_url()), &owner).await
}

async fn read(rpc: &Rpc, owner: &str) -> Result<Vec<LpPosition>> {
    let mut nfts = vec![];
    for program in [TOKEN, TOKEN_2022] {
        let r = rpc
            .call(
                "getTokenAccountsByOwner",
                json!([owner, {"programId": program}, {"encoding": "jsonParsed", "commitment": "confirmed"}]),
            )
            .await?;
        nfts.extend(nft_mints(&r)?);
    }
    let addrs: Vec<Pubkey> = nfts.iter().map(position_address).collect();
    let found: Vec<(Pubkey, Position)> = addrs
        .iter()
        .copied()
        .zip(accounts(rpc, &addrs).await?)
        .filter_map(|(a, d)| Some((a, decode_position(&d?)?)))
        .collect();
    if found.is_empty() {
        return Ok(vec![]);
    }

    let pool_keys = unique(found.iter().map(|(_, p)| p.whirlpool));
    let pools: HashMap<Pubkey, Pool> = pool_keys
        .iter()
        .copied()
        .zip(accounts(rpc, &pool_keys).await?)
        .filter_map(|(k, d)| Some((k, decode_pool(&d?)?)))
        .collect();

    let array_keys = unique(found.iter().flat_map(|(_, p)| {
        let pool = pools.get(&p.whirlpool);
        pool.into_iter()
            .flat_map(|pool| [p.lower, p.upper].map(|t| array_key(p, pool, t)))
    }));
    let arrays: HashMap<Pubkey, Vec<u8>> = array_keys
        .iter()
        .copied()
        .zip(accounts(rpc, &array_keys).await?)
        .filter_map(|(k, d)| Some((k, d?)))
        .collect();

    let mints = unique(pools.values().flat_map(|p| p.mints));
    let tokens = tokens(rpc, &mints).await?;

    Ok(found
        .iter()
        .filter_map(|(addr, p)| {
            let pool = pools.get(&p.whirlpool)?;
            let [lower, upper] = [p.lower, p.upper].map(|t| {
                let a = arrays.get(&array_key(p, pool, t))?;
                fee_growth_outside(a, t, pool.tick_spacing)
            });
            let outside = lower.zip(upper).map(|(l, u)| [l, u]);
            let [a, b] = pool.mints.map(|m| tokens.get(&m).copied());
            Some(lp_position(addr, p, pool, outside, [a?, b?]))
        })
        .collect())
}

fn array_key(p: &Position, pool: &Pool, tick: i32) -> Pubkey {
    tick_array_address(&p.whirlpool, array_start(tick, pool.tick_spacing))
}

fn unique(it: impl Iterator<Item = Pubkey>) -> Vec<Pubkey> {
    let mut seen = HashSet::new();
    it.filter(|k| seen.insert(*k)).collect()
}

/// Mints held as exactly 1 of a 0-decimal token: every position NFT, plus any other NFT.
fn nft_mints(r: &Value) -> Result<Vec<Pubkey>> {
    let mut out = vec![];
    for a in r["value"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let info = &a["account"]["data"]["parsed"]["info"];
        let amt = &info["tokenAmount"];
        if amt["amount"] == "1" && amt["decimals"] == 0 {
            out.push(pubkey(info["mint"].as_str().unwrap_or_default())?);
        }
    }
    Ok(out)
}

/// Raw data per key, in order; `None` for missing accounts.
async fn accounts(rpc: &Rpc, keys: &[Pubkey]) -> Result<Vec<Option<Vec<u8>>>> {
    let mut out = Vec::with_capacity(keys.len());
    for chunk in keys.chunks(100) {
        let keys: Vec<String> = chunk.iter().map(Pubkey::to_string).collect();
        let r = rpc
            .call(
                "getMultipleAccounts",
                json!([keys, {"encoding": "base64", "commitment": "confirmed"}]),
            )
            .await?;
        let values = r["value"]
            .as_array()
            .ok_or_else(|| Error::Decode("getMultipleAccounts".into()))?;
        out.extend(
            values
                .iter()
                .map(|v| v["data"][0].as_str().and_then(|s| B64.decode(s).ok())),
        );
    }
    Ok(out)
}

async fn tokens(rpc: &Rpc, mints: &[Pubkey]) -> Result<HashMap<Pubkey, Token>> {
    let ids: Vec<String> = mints.iter().map(Pubkey::to_string).collect();
    // Prices only add USD; amounts and fees still show without them.
    // shortcut: one call, Jupiter caps ids at 50; chunk once wallets span 25+ pools.
    let px = usd_prices(&ids.join(",")).await.unwrap_or_else(|e| {
        tracing::warn!("lp prices: {e}");
        Value::Null
    });
    Ok(mints
        .iter()
        .zip(&ids)
        .zip(accounts(rpc, mints).await?)
        .filter_map(|((m, id), d)| {
            let decimals = *d?.get(MINT_DECIMALS_AT)?;
            let usd = px[id]["usdPrice"].as_f64();
            Some((*m, Token { decimals, usd }))
        })
        .collect())
}

async fn usd_prices(ids: &str) -> Result<Value> {
    let net = |e: reqwest::Error| Error::Network(e.without_url().to_string());
    reqwest::Client::new()
        .get(PRICE)
        .query(&[("ids", ids)])
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(net)?
        .json()
        .await
        .map_err(net)
}

fn pubkey(s: &str) -> Result<Pubkey> {
    Pubkey::from_str(s).map_err(|e| Error::Decode(format!("pubkey {s}: {e}")))
}

fn whirlpool_program() -> Pubkey {
    Pubkey::from_str(WHIRLPOOL).expect("const pubkey")
}

fn position_address(mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"position", mint.as_ref()], &whirlpool_program()).0
}

fn tick_array_address(pool: &Pubkey, start: i32) -> Pubkey {
    let start = start.to_string();
    let seeds: [&[u8]; 3] = [b"tick_array", pool.as_ref(), start.as_bytes()];
    Pubkey::find_program_address(&seeds, &whirlpool_program()).0
}

fn array_start(tick: i32, spacing: u16) -> i32 {
    let span = TICKS_PER_ARRAY * i32::from(spacing);
    tick.div_euclid(span) * span
}

fn u128_at(d: &[u8], o: usize) -> u128 {
    u128::from_le_bytes(d[o..o + 16].try_into().unwrap())
}
fn u64_at(d: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}
fn i32_at(d: &[u8], o: usize) -> i32 {
    i32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
fn key_at(d: &[u8], o: usize) -> Pubkey {
    Pubkey::new_from_array(d[o..o + 32].try_into().unwrap())
}

fn decode_position(d: &[u8]) -> Option<Position> {
    (d.len() == POSITION_LEN).then(|| Position {
        whirlpool: key_at(d, 8),
        liquidity: u128_at(d, 72),
        lower: i32_at(d, 88),
        upper: i32_at(d, 92),
        checkpoint: [u128_at(d, 96), u128_at(d, 120)],
        owed: [u64_at(d, 112), u64_at(d, 136)],
    })
}

fn decode_pool(d: &[u8]) -> Option<Pool> {
    (d.len() == POOL_LEN).then(|| Pool {
        tick_spacing: u16::from_le_bytes([d[41], d[42]]),
        sqrt_price: u128_at(d, 65),
        tick: i32_at(d, 81),
        mints: [key_at(d, 101), key_at(d, 181)],
        fee_growth: [u128_at(d, 165), u128_at(d, 245)],
    })
}

/// Tick `tick`'s fee_growth_outside (a, b); zero when uninitialized. Fixed (legacy) or dynamic array.
fn fee_growth_outside(d: &[u8], tick: i32, spacing: u16) -> Option<[u128; 2]> {
    let i = (tick - i32_at(d, 8)) / i32::from(spacing);
    if !(0..TICKS_PER_ARRAY).contains(&i) {
        return None;
    }
    let o = if d.len() == FIXED_TICK_ARRAY_LEN {
        12 + i as usize * TICK_LEN
    } else {
        // Dynamic: start, whirlpool, bitmap, then 88 × (tag, data only when tag == 1).
        let mut o = 60;
        for _ in 0..i {
            o += if *d.get(o)? == 1 { TICK_LEN } else { 1 };
        }
        o
    };
    // Both layouts: initialized byte, liquidity_net, liquidity_gross, then the two growths.
    match *d.get(o)? {
        0 => Some([0, 0]),
        _ if d.len() >= o + 65 => Some([u128_at(d, o + 33), u128_at(d, o + 49)]),
        _ => None,
    }
}

/// Q64.64 fee growth inside [lower, upper]; Orca's wrapping math.
fn fee_growth_inside(
    tick: i32,
    lower: i32,
    upper: i32,
    global: u128,
    lower_out: u128,
    upper_out: u128,
) -> u128 {
    let below = if tick >= lower {
        lower_out
    } else {
        global.wrapping_sub(lower_out)
    };
    let above = if tick < upper {
        upper_out
    } else {
        global.wrapping_sub(upper_out)
    };
    global.wrapping_sub(below).wrapping_sub(above)
}

/// Uncollected fees in raw token units.
fn fees_raw(liquidity: u128, inside: u128, checkpoint: u128, owed: u64) -> f64 {
    owed as f64 + inside.wrapping_sub(checkpoint) as f64 * liquidity as f64 / Q64
}

fn sqrt_at(tick: i32) -> f64 {
    1.0001f64.powf(f64::from(tick) / 2.0)
}

/// `outside`: fee_growth_outside of the lower then the upper tick; `None` leaves fees unknown.
fn lp_position(
    addr: &Pubkey,
    p: &Position,
    pool: &Pool,
    outside: Option<[[u128; 2]; 2]>,
    tokens: [Token; 2],
) -> LpPosition {
    let scale = |raw: f64, t: &Token| raw / 10f64.powi(i32::from(t.decimals));
    let px = |sqrt: f64| {
        sqrt * sqrt * 10f64.powi(i32::from(tokens[0].decimals) - i32::from(tokens[1].decimals))
    };
    let (sl, su) = (sqrt_at(p.lower), sqrt_at(p.upper));
    let sc = (pool.sqrt_price as f64 / Q64).clamp(sl, su);
    let l = p.liquidity as f64;
    let amounts = [
        scale(l * (su - sc) / (sc * su), &tokens[0]),
        scale(l * (sc - sl), &tokens[1]),
    ];
    let fees = outside.map(|outside| {
        [0, 1].map(|i| {
            let inside = fee_growth_inside(
                pool.tick,
                p.lower,
                p.upper,
                pool.fee_growth[i],
                outside[0][i],
                outside[1][i],
            );
            scale(
                fees_raw(p.liquidity, inside, p.checkpoint[i], p.owed[i]),
                &tokens[i],
            )
        })
    });
    let usd = |x: [f64; 2]| Some(x[0] * tokens[0].usd? + x[1] * tokens[1].usd?);
    LpPosition {
        protocol: LpProtocol::Orca,
        pool: p.whirlpool.to_string(),
        position_id: addr.to_string(),
        lower_px: Some(px(sl)),
        upper_px: Some(px(su)),
        in_range: Some(p.lower <= pool.tick && pool.tick < p.upper),
        amount_base: amounts[0],
        amount_quote: amounts[1],
        value_usd: usd(amounts),
        fees_usd: fees.and_then(usd),
        entry_px: None,
        deposited_usd: None,
        opened_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POOL: &str = "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE";
    const POSITION: &str = "HpwXk8gBXYtVFvs7SCsq4t2uL4dxW3ZZKdhcHibzq1ff";
    const POSITION_MINT: &str = "EDq5xzJXVkafSMy6muSLvT9GXi5m7nESbqfEyvnpup6w";
    const OWNER: &str = "9z4rZ1hjspAXHkG8CSTXqAUk22kv19noDf7rvdTa5WHJ";

    fn pk(s: &str) -> Pubkey {
        pubkey(s).unwrap()
    }

    /// SOL/USDC pool, a position on it and its two tick arrays, from one getMultipleAccounts.
    fn fixture() -> Vec<Vec<u8>> {
        let v: Value =
            serde_json::from_str(include_str!("../fixtures/orca_position.json")).unwrap();
        v["result"]["value"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| B64.decode(a["data"][0].as_str().unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn derives_position_and_tick_array_addresses() {
        assert_eq!(position_address(&pk(POSITION_MINT)), pk(POSITION));
        assert_eq!(array_start(-28600, 4), -28864);
        assert_eq!(array_start(-28112, 4), -28160);
        assert_eq!(array_start(-1, 4), -352);
        assert_eq!(array_start(351, 4), 0);
        assert_eq!(
            tick_array_address(&pk(POOL), -28864),
            pk("12DPvQJWdEv68TUTGHYqTtUJMeeuHANCVRQLVcyWtf2e")
        );
        assert_eq!(
            tick_array_address(&pk(POOL), -28160),
            pk("6vhh7oLdiaVFLhdMCWWAasAXsHj23BL2dXyC3XUitt9D")
        );
    }

    // Known answers from an independent decoder over the same fixture.
    #[test]
    fn decodes_fixture_and_values_the_position() {
        let f = fixture();
        let pool = decode_pool(&f[0]).unwrap();
        let p = decode_position(&f[1]).unwrap();
        assert_eq!(p.whirlpool, pk(POOL));
        assert_eq!(pool.tick_spacing, 4);
        assert_eq!(pool.tick, -28610);
        assert_eq!((p.lower, p.upper), (-28600, -28112));
        assert_eq!(p.liquidity, 25_412_846_755_997);
        assert_eq!(p.owed, [21_996_242, 8_670]);
        assert_eq!(
            pool.mints,
            [
                pk("So11111111111111111111111111111111111111112"),
                pk("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"),
            ]
        );

        let lower = fee_growth_outside(&f[2], p.lower, 4).unwrap();
        let upper = fee_growth_outside(&f[3], p.upper, 4).unwrap();
        let raw = [0, 1].map(|i| {
            let inside = fee_growth_inside(
                pool.tick,
                p.lower,
                p.upper,
                pool.fee_growth[i],
                lower[i],
                upper[i],
            );
            fees_raw(p.liquidity, inside, p.checkpoint[i], p.owed[i])
        });
        assert!((raw[0] / 40_167_851_100.0 - 1.0).abs() < 1e-9, "{raw:?}");
        assert!((raw[1] / 2_295_046_424.0 - 1.0).abs() < 1e-9, "{raw:?}");

        let sol = Token {
            decimals: 9,
            usd: Some(100.0),
        };
        let usdc = Token {
            decimals: 6,
            usd: Some(1.0),
        };
        let lp = lp_position(&pk(POSITION), &p, &pool, Some([lower, upper]), [sol, usdc]);
        assert_eq!(lp.in_range, Some(false));
        assert!((lp.amount_base - 2_559.435_171_835).abs() < 1e-6);
        assert_eq!(lp.amount_quote, 0.0);
        let fees_usd = 40.167_851_100 * 100.0 + 2_295.046_424;
        assert!((lp.fees_usd.unwrap() - fees_usd).abs() < 1e-6);
        assert!((lp.value_usd.unwrap() - 255_943.517_183_5).abs() < 1e-3);
        let (lo, hi) = (lp.lower_px.unwrap(), lp.upper_px.unwrap());
        assert!(lo < hi && (57.0..58.0).contains(&lo), "{lo} {hi}");

        let unknown = lp_position(&pk(POSITION), &p, &pool, None, [sol, usdc]);
        assert_eq!(unknown.fees_usd, None);
    }

    #[test]
    fn fee_growth_wraps() {
        let global = 10;
        // Lower tick's outside growth sits just under the u128 wrap (-5).
        let inside = fee_growth_inside(0, -4, 4, global, u128::MAX - 4, 3);
        assert_eq!(inside, 12);
        // Checkpoint at -1: growth since is 13; liquidity 1.0 in Q64 terms.
        assert_eq!(fees_raw(1 << 64, inside, u128::MAX, 7), 20.0);
        // Out of range on each side uses global − outside.
        assert_eq!(fee_growth_inside(-8, -4, 4, 100, 30, 20), 10);
        assert_eq!(fee_growth_inside(8, -4, 4, 100, 20, 30), 10);
    }

    #[test]
    fn reads_dynamic_tick_arrays() {
        let mut d = vec![0u8; 60];
        d[8..12].copy_from_slice(&(-352i32).to_le_bytes());
        d.push(0);
        let mut tick = |a: u128, b: u128| {
            d.push(1);
            d.extend([0u8; 32]);
            d.extend(a.to_le_bytes());
            d.extend(b.to_le_bytes());
            d.extend([0u8; 48]);
        };
        tick(1, 2);
        tick(3, 4);
        d.extend(vec![0u8; 85]);
        assert_eq!(fee_growth_outside(&d, -352, 4), Some([0, 0]));
        assert_eq!(fee_growth_outside(&d, -348, 4), Some([1, 2]));
        assert_eq!(fee_growth_outside(&d, -344, 4), Some([3, 4]));
        assert_eq!(fee_growth_outside(&d, -340, 4), Some([0, 0]));
        assert_eq!(fee_growth_outside(&d, 0, 4), None);
    }

    #[test]
    fn keeps_single_zero_decimal_tokens() {
        let acct = |mint: &str, amount: &str, decimals: u8| {
            json!({"account": {"data": {"parsed": {"info": {"mint": mint,
                "tokenAmount": {"amount": amount, "decimals": decimals}}}}}})
        };
        let r = json!({"value": [acct(POSITION_MINT, "1", 0), acct(POOL, "1", 6), acct(OWNER, "2", 0)]});
        assert_eq!(nft_mints(&r).unwrap(), vec![pk(POSITION_MINT)]);
    }

    #[tokio::test]
    #[ignore = "live: mainnet RPC"]
    async fn live_reads_a_public_wallet() {
        let url = std::env::var("SOLANA_RPC_URL").unwrap_or_else(|_| crate::PUBLIC_RPC.into());
        let got = read(&Rpc::new(&url), OWNER).await.unwrap();
        let p = got.iter().find(|p| p.position_id == POSITION).unwrap();
        assert_eq!(p.pool, POOL);
        assert!(p.fees_usd.is_some() && p.value_usd.is_some(), "{p:?}");
    }
}
