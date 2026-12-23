//! Live swaps on a surfpool mainnet fork: real Jupiter quotes and txs, throwaway keys.
//! Run: see README "Tests" (needs `--test-threads=1`; keyless Jupiter rate-limits).

use std::sync::Arc;

use desk_engine::pair::{self, LegExec, PairExec, PairLegSpec, PairSpec, PairStatus};
use desk_model::{Decimal, MarketKind, OrderStatus};
use desk_signer::{KeySigner, Keystore, SystemClock};

use super::*;
use crate::tests::FakeVault;

const BONK: &str = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";
const BONK_UNIT: u64 = 100_000;

fn url() -> String {
    std::env::var("SURFPOOL_RPC").expect("SURFPOOL_RPC = a surfpool mainnet fork")
}

/// Fresh key funded with 1 SOL and `usdc` raw USDC. The cheatcodes fail on a real cluster, so
/// nothing is ever sent there.
async fn wallet(rpc: &Rpc, usdc: u64) -> KeySigner {
    let ks = Keystore::new(Box::new(FakeVault::default()), Box::new(SystemClock));
    ks.create("t").unwrap();
    let signer = ks.signer("t").unwrap();
    let me = signer.pubkey().to_string();
    let sol = json!([me, {"lamports": 1_000_000_000u64}]);
    rpc.call("surfnet_setAccount", sol).await.unwrap();
    let usdc = json!([me, USDC_MINT, {"amount": usdc}]);
    rpc.call("surfnet_setTokenAccount", usdc).await.unwrap();
    signer
}

async fn held(rpc: &Rpc, owner: &Pubkey, mint: &str) -> u64 {
    let params = json!([owner.to_string(), {"mint": mint}, {"encoding": "jsonParsed"}]);
    let r = rpc.call("getTokenAccountsByOwner", params).await.unwrap();
    let amount = |a: &Value| -> u64 {
        let info = &a["account"]["data"]["parsed"]["info"];
        info["tokenAmount"]["amount"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    };
    r["value"].as_array().unwrap().iter().map(amount).sum()
}

fn bonk(side: OrderSide, size: Size) -> SpotQuoteRequest {
    SpotQuoteRequest {
        mint: BONK.into(),
        side,
        size,
        slippage_bps: 100,
        money: SpotMoney::Usdc,
        spend: None,
    }
}

#[tokio::test]
#[ignore]
async fn surfpool_swaps_buy_then_sell() {
    let rpc = Rpc::new(&url());
    let signer = wallet(&rpc, 100_000_000).await;
    let me = signer.pubkey();

    let buy = quote(bonk(OrderSide::Buy, Size::Usd(5.into())))
        .await
        .unwrap();
    let (r, _) = execute(&rpc, &signer, &buy.quote_id, PAIR_FEE, None)
        .await
        .unwrap();
    assert_eq!(r.status, OrderStatus::Filled);
    assert_eq!(held(&rpc, &me, USDC_MINT).await, 95_000_000);
    let got = held(&rpc, &me, BONK).await;
    let ui = got as f64 / BONK_UNIT as f64;
    assert!(
        ui >= buy.out_amount * 0.99,
        "{ui} vs quoted {}",
        buy.out_amount
    );
    assert!((r.filled_size - ui).abs() < 1e-6, "{r:?}");

    let half = got / BONK_UNIT / 2;
    let sell = quote(bonk(OrderSide::Sell, Size::Base(half.into())))
        .await
        .unwrap();
    execute(&rpc, &signer, &sell.quote_id, PAIR_FEE, None)
        .await
        .unwrap();
    assert_eq!(held(&rpc, &me, BONK).await, got - half * BONK_UNIT);
    let usdc = (held(&rpc, &me, USDC_MINT).await - 95_000_000) as f64 / 1e6;
    assert!(
        usdc >= sell.out_amount * 0.99,
        "{usdc} vs quoted {}",
        sell.out_amount
    );
}

/// Appends a top-level ix to a v0 message with fewer than 128 static keys.
fn push_ix(tx: &mut Tx, program: u8, accounts: &[u8], data: &[u8]) {
    let m = &mut tx.message;
    let shortvec = |m: &[u8], pos: &mut usize| {
        let mut n = 0;
        for i in 0.. {
            let b = m[*pos];
            *pos += 1;
            n |= ((b & 0x7f) as usize) << (7 * i);
            if b & 0x80 == 0 {
                break;
            }
        }
        n
    };
    let ixs_at = 5 + 32 * m[4] as usize + 32;
    let mut pos = ixs_at + 1;
    for _ in 0..m[ixs_at] {
        pos += 1;
        pos += shortvec(m, &mut pos);
        pos += shortvec(m, &mut pos);
    }
    m[ixs_at] += 1;
    let ix = [
        &[program, accounts.len() as u8][..],
        accounts,
        &[data.len() as u8],
        data,
    ]
    .concat();
    m.splice(pos..pos, ix);
}

#[tokio::test]
#[ignore]
async fn surfpool_refuses_tampered_swaps() {
    let rpc = Rpc::new(&url());
    let user = wallet(&rpc, 10_000_000).await.pubkey();
    for side in [OrderSide::Buy, OrderSide::Sell] {
        let size = if side == OrderSide::Buy {
            Size::Usd(1.into())
        } else {
            Size::Base(1000.into())
        };
        let q = quote(bonk(side, size)).await.unwrap();
        let s = take(&q.quote_id, now_s()).unwrap();
        let (mut tx, _, loaded) = build_swap(&rpc, &user, &s, PAIR_FEE.request())
            .await
            .unwrap();
        check(&tx, &user, &loaded, &s, PAIR_FEE.cap().unwrap(), None).unwrap();

        let keys: Vec<&[u8]> = tx.message[5..5 + 32 * tx.message[4] as usize]
            .chunks(32)
            .collect();
        let at = |k: &str| keys.iter().position(|x| *x == pk(k)).unwrap() as u8;
        let (system, stranger) = (at(SYSTEM), at(JUP6));
        let transfer = [&2u32.to_le_bytes()[..], &1_000_000u64.to_le_bytes()].concat();
        push_ix(&mut tx, system, &[0, stranger], &transfer);
        let e = check(&tx, &user, &loaded, &s, PAIR_FEE.cap().unwrap(), None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("System instruction"), "{side:?}: {e}");
    }
}

fn pk(s: &str) -> [u8; 32] {
    Pubkey::from_base58(s).unwrap().0
}

/// Perp leg stand-in: fills every order in full.
struct Perp;

#[async_trait]
impl Venue for Perp {
    fn id(&self) -> VenueId {
        VenueId::Phoenix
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
    async fn place_order(&self, req: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        let Size::Base(size) = req.size else {
            unreachable!()
        };
        Ok(OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: None,
            status: OrderStatus::Filled,
            filled_size: size.to_string().parse().unwrap(),
            avg_price: Some(0.00002),
            tx_signature: None,
            message: None,
        })
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(data_only())
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Ok(None)
    }
}

fn market(venue: VenueId, kind: MarketKind, symbol: &str, name: &str) -> Market {
    Market {
        id: Market::make_id(venue, symbol),
        venue,
        kind,
        symbol: symbol.into(),
        name: name.into(),
        decimals: 8,
        tick: 0.00000001,
        lot: Some(1.0),
        min_size: None,
        max_leverage: Some(5),
        event_id: None,
        isolated_only: false,
        min_notional_usd: None,
        costs: None,
        address: None,
        pool: None,
        image: None,
        coin_id: None,
        dex: None,
    }
}

#[tokio::test]
#[ignore]
async fn surfpool_spot_long_leg_opens_and_closes() {
    let rpc = Rpc::new(&url());
    let signer = Arc::new(wallet(&rpc, 100_000_000).await);
    let owner = signer.pubkey();
    // ~$3 of BONK, whole tokens (lot 1)
    let px = quote(bonk(OrderSide::Buy, Size::Usd(3.into())))
        .await
        .unwrap();
    let size = Decimal::from(px.out_amount as u64);
    let leg = |venue: Arc<dyn Venue>, market| LegExec {
        venue,
        signer: signer.clone(),
        market,
    };
    let spot = JupSpotVenue {
        rpc: Rpc::new(&url()),
        unknown: Mutex::default(),
    };
    let x = PairExec {
        long: leg(
            Arc::new(spot),
            market(VenueId::Solana, MarketKind::Spot, BONK, "BONK-SPOT"),
        ),
        short: leg(
            Arc::new(Perp),
            market(VenueId::Phoenix, MarketKind::Perp, "BONK", "BONK-PERP"),
        ),
        owner,
    };
    let spec = PairSpec {
        long: PairLegSpec {
            venue: VenueId::Solana,
            symbol: BONK.into(),
        },
        short: PairLegSpec {
            venue: VenueId::Phoenix,
            symbol: "BONK".into(),
        },
        size,
        leverage: 1,
        max_slippage_bps: 100,
        auto_close: false,
        coin_id: None,
    };

    let p = pair::open("surf".into(), &spec, size, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Open, "{p:?}");
    // spot fills land a fraction off the base size; under one lot stays as residual
    assert!((p.long.size - p.short.size).abs() < Decimal::ONE, "{p:?}");
    let tokens = held(&rpc, &owner, BONK).await as f64 / BONK_UNIT as f64;
    assert!(tokens >= p.long.size.to_string().parse::<f64>().unwrap());

    let c = pair::close(p, &x, &|_| {}).await;
    assert_eq!(c.status, PairStatus::Closed, "{c:?}");
    assert!(
        held(&rpc, &owner, BONK).await < BONK_UNIT,
        "only sub-lot dust left"
    );
}
