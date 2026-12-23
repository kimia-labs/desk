// GENERATED from crates/model + client/src-tauri/src/dto.rs. Do not edit.
// Regenerate (from main/): UPDATE_TS=1 cargo test --manifest-path client/src-tauri/Cargo.toml ts_types

export type VenueId = "pacifica" | "phoenix" | "jupiter_predict" | "hyperliquid" | "solana";

export type VenueStatus = "ok" | "stale" | "disconnected" | "needs_key";

export type MarketKind = "perp" | "prediction" | "spot";

export type Side = "long" | "short" | "yes" | "no";

export type Position = { venue: VenueId, kind: MarketKind, 
/**
 * Canonical coin for perps ("SOL"), market id for predictions.
 */
symbol: string, side: Side, 
/**
 * Perps: base units. Predictions: shares.
 */
size: number, 
/**
 * Perps: USD price. Predictions: price per share 0–1.
 */
entry: number, mark: number, uPnl: number, margin: number, liqPx?: number, equityUsd: number, 
/**
 * Predictions: resolved in the holder's favour and not yet claimed.
 */
claimable?: boolean, 
/**
 * Predictions: on-chain position account (Jupiter Predict position PDA), used for claim / sell.
 */
positionPubkey?: string, 
/**
 * Perps: active take-profit / stop-loss trigger prices on this position.
 */
takeProfit?: number, stopLoss?: number, 
/**
 * Perps: None = the venue doesn't say.
 */
marginMode?: MarginMode, };

export type MarginMode = "cross" | "isolated";

export type SpotBalance = { 
/**
 * "HYPE", "USDC".
 */
token: string, total: number, 
/**
 * Part of `total` held by open orders (or, on a unified account, by positions).
 */
held: number, 
/**
 * None when Desk has no price for it.
 */
usd?: number, 
/**
 * The venue's own market that sells it for dollars.
 */
symbol?: string, };

export type MarginPool = { group: string, equityUsd: number, availableUsd: number, };

export type VenueTwap = { venue: VenueId, id: string, symbol: string, side: OrderSide, size: number, filled: number, avgPrice?: number, minutes: number, reduceOnly: boolean, 
/**
 * Unix ms.
 */
startedAt: number, };

export type OpenOrderType = "limit" | "market" | "stop_market" | "stop_limit" | "take_profit_market" | "take_profit_limit";

export type OpenOrder = { venue: VenueId, symbol: string, side: OrderSide, 
/**
 * Predictions only.
 */
outcome?: Side, 
/**
 * None for market/pending orders.
 */
price?: number, 
/**
 * Remaining size (base units / shares).
 */
size: number, status: OrderStatus, orderType: OpenOrderType, 
/**
 * Trigger orders: the price that fires them.
 */
triggerPrice?: number, 
/**
 * Can only close a position. A trigger order without it OPENS one.
 */
reduceOnly: boolean, 
/**
 * What a replacement must carry over. None = not known, so it can't be re-placed safely.
 */
terms?: OrderTerms, venueOrderId: string, clientId?: string, 
/**
 * Unix ms.
 */
createdAt?: number, };

export type OrderTerms = { postOnly: boolean, takeProfit?: TpSl | null, stopLoss?: TpSl | null, };

export type Fill = { id: string, venue: VenueId, symbol: string, side: OrderSide, price: number, size: number, feeUsd: number, 
/**
 * Realized PnL when the venue reports it.
 */
pnlUsd?: number, 
/**
 * Unix ms.
 */
at: number, 
/**
 * The venue's id of the order it filled.
 */
orderId?: string, 
/**
 * On-chain venues.
 */
txSig?: string, };

export type VenueAccount = { venue: VenueId, status: VenueStatus, equityUsd: number, uPnl: number, positions: Array<Position>, openOrders: Array<OpenOrder>, collateralUsd?: number, availableUsd?: number, marginUsedUsd?: number, 
/**
 * Venues with a spot side (Hyperliquid).
 */
balances?: Array<SpotBalance>, pools?: Array<MarginPool>, 
/**
 * Running TWAPs the venue works itself.
 */
twaps?: Array<VenueTwap>, };

export type Desk = { totalEquityUsd: number, uPnl: number, venues: Array<VenueAccount>, };

export type Market = { 
/**
 * Unique: "{venue}:{symbol}".
 */
id: string, venue: VenueId, kind: MarketKind, 
/**
 * Canonical coin for perps ("SOL"), market id for predictions.
 */
symbol: string, 
/**
 * Venue display name: "SOL-PERP", or the question for predictions.
 */
name: string, 
/**
 * Decimals shown for prices.
 */
decimals: number, tick: number, 
/**
 * Size step (base units). Absent for predictions.
 */
lot?: number, minSize?: number, maxLeverage?: number, eventId?: string, 
/**
 * Isolated-margin only: some Phoenix and Hyperliquid builder perps.
 */
isolatedOnly: boolean, 
/**
 * Smallest opening order in USD notional, where the venue has one (Pacifica).
 */
minNotionalUsd?: number, 
/**
 * Venue fees and maintenance margin (perps), for backtests and estimates.
 */
costs?: Costs, 
/**
 * Spot: token mint.
 */
address?: string, 
/**
 * Spot: primary pool, the one price source for ticker, chart and stream.
 */
pool?: string, image?: string, 
/**
 * Spot: CoinGecko coin id, when the token is listed there.
 */
coinId?: string, 
/**
 * Spot: DEX of the primary pool.
 */
dex?: string, };

export type Costs = { takerFee: number, makerFee: number, 
/**
 * Equity below `maint_margin × notional` gets liquidated.
 */
maintMargin: number, };

export type Ticker = { marketId: string, 
/**
 * Perps: USD top-of-book mid once streamed (else mark). Predictions: Yes price 0–1.
 * Spot: `base_token_price_usd` of the primary pool (`Market.pool`).
 */
last: number, 
/**
 * Perps mark price (funding, uPnL, liquidation). None for predictions.
 */
mark?: number, 
/**
 * Fraction: 0.0076 = +0.76%.
 */
change24h: number, 
/**
 * None until known. Pacifica/Phoenix: from cached 1h candles; Jupiter: never.
 */
high24h?: number, low24h?: number, 
/**
 * None when the venue doesn't provide it (Jupiter Predict).
 */
volume24h?: number, 
/**
 * Perps only.
 */
openInterestUsd?: number, 
/**
 * Hourly funding as a fraction, perps only. Positive = longs pay shorts.
 */
fundingLong?: number, fundingShort?: number, 
/**
 * Oracle / index price, perps only.
 */
indexPrice?: number, 
/**
 * Unix ms of the next funding settlement. None when the venue has no published schedule.
 */
nextFundingAt?: number, 
/**
 * Spot: real market cap only, never FDV (that is `fdv_usd`).
 */
marketCapUsd?: number, fdvUsd?: number, 
/**
 * Spot: primary pool reserve, USD.
 */
liquidityUsd?: number, 
/**
 * Unix ms.
 */
updatedAt: number, };

export type Level = { price: number, size: number, venue: VenueId, };

export type Book = { 
/**
 * Best first.
 */
bids: Array<Level>, 
/**
 * Best first.
 */
asks: Array<Level>, 
/**
 * Unix ms.
 */
updatedAt: number, };

export type Candle = { 
/**
 * Unix seconds, bar open.
 */
time: number, open: number, high: number, low: number, close: number, volume: number, };

export type FundingRate = { 
/**
 * Unix ms of settlement.
 */
time: number, 
/**
 * Hourly, as a fraction. Positive = longs pay shorts.
 */
rate: number, };

export type FundingPayment = { symbol: string, 
/**
 * USD; positive = received.
 */
payoutUsd: number, 
/**
 * Position size it was paid on, base units (unsigned).
 */
positionSize: number, 
/**
 * Unix ms.
 */
at: number, };

export type TransferKind = "deposit" | "withdrawal" | "internal";

export type Transfer = { kind: TransferKind, 
/**
 * USD when it moved.
 */
usd: number, asset: string, 
/**
 * Of `asset`, signed like `usd`.
 */
amount: number, 
/**
 * Unix ms.
 */
at: number, 
/**
 * The venue's transaction id (a Solana signature or a Hyperliquid hash), when it gives one.
 */
tx: string | null, };

export type VenueTransfers = { venue: VenueId, transfers: Array<Transfer>, 
/**
 * Unix ms since when none is missing; 0 = since the first one.
 */
from: number, 
/**
 * Why the list couldn't be read.
 */
problem: string | null, };

export type MoveKind = "deposit" | "withdrawal" | "send";

export type MoveStatus = "sent" | "done" | "failed";

export type OwnMove = { id: string, owner: string, kind: MoveKind, 
/**
 * None for a send.
 */
venue: VenueId | null, 
/**
 * "SOL", "USDC" or a mint.
 */
asset: string, 
/**
 * Always positive.
 */
amount: number, 
/**
 * Where a send went.
 */
to: string | null, 
/**
 * Unix ms.
 */
at: number, status: MoveStatus, 
/**
 * Solana signature.
 */
tx: string | null, 
/**
 * Why it failed.
 */
note: string | null, 
/**
 * Block height after which `tx` can't land any more.
 */
lastValid: number | null, };

export type SendPreview = { id: string, to: string, 
/**
 * None: SOL.
 */
mint: string | null, 
/**
 * Exact decimal string.
 */
amount: string, 
/**
 * The most the network takes.
 */
networkFeeSol: number, 
/**
 * One-time cost of the receiver's token account; 0 when it exists.
 */
accountCostSol: number, 
/**
 * Things to be sure about before sending.
 */
warnings: Array<string>, };

export type VenueHistory = { venue: VenueId, fills: Array<Fill>, 
/**
 * Unix ms since when no fill is missing; 0 = since the first one. None: never read.
 */
from: number | null, funding: Array<FundingPayment>, 
/**
 * The same for `funding`.
 */
fundingFrom: number | null, 
/**
 * Why the newest rows may be missing: the venue couldn't be read just now.
 */
problem: string | null, };

export type OrderFrom = "desk" | "ticket" | "quick_buy" | "hotkey" | "chart" | "ladder" | "positions" | "orders" | "panic" | "cli" | "algo" | "pair" | "strategy" | "loss_limit" | "stop_guard" | "copy" | "spot_order" | "telegram";

export type OrderAction = "place" | "swap" | "cancel" | "move" | "cancel_all" | "set_stops" | "check";

export type OrderOutcomeKind = "sent" | "accepted" | "refused" | "unknown";

export type OrderLogEntry = { id: string, 
/**
 * Unix ms when it left.
 */
at: number, from: OrderFrom, wallet: string | null, venue: VenueId, action: OrderAction, symbol: string | null, 
/**
 * "buy 2 at 140, post only".
 */
what: string, clientId: string | null, outcome: OrderOutcomeKind, 
/**
 * What the venue said, or why it was refused.
 */
answer: string | null, venueOrderId: string | null, txSignature: string | null, 
/**
 * Without the time Touch ID waited, when it got that far.
 */
latencyMs: number | null, };

export type Trade = { price: number, 
/**
 * Base units.
 */
size: number, 
/**
 * Taker side.
 */
side: OrderSide, 
/**
 * Unix ms.
 */
time: number, 
/**
 * Venue flagged it a liquidation (Pacifica only; others always false).
 */
liquidation: boolean, 
/**
 * Spot: notional in USD.
 */
usd?: number, 
/**
 * Spot: the transaction's fee payer (`tx_from_address`).
 */
trader?: string, 
/**
 * Spot: transaction signature.
 */
tx?: string, };

export type PredictionOutcome = { marketId: string, label: string, };

export type PredictionEvent = { id: string, title: string, category: string, 
/**
 * Unix ms.
 */
endsAt: number, volumeUsd: number, source: string, outcomes: Array<PredictionOutcome>, };

export type PredictionQuote = { 
/**
 * Contracts bought or sold.
 */
contracts: number, 
/**
 * Average fill price of the chosen outcome, 0–1.
 */
avgPrice: number, 
/**
 * contracts × avg_price.
 */
notionalUsd: number, 
/**
 * Jupiter's fee (2% of notional).
 */
protocolFeeUsd: number, 
/**
 * Polymarket's taker fee (rate × contracts × p × (1 − p)).
 */
venueFeeUsd: number, feeUsd: number, 
/**
 * Buy: USD spent (notional + fees; the rest of the deposit is refunded).
 * Sell: USD received (notional − fees).
 */
totalUsd: number, 
/**
 * Average vs best price, basis points, ≥ 0.
 */
slippageBps: number, 
/**
 * $1 per contract if the outcome wins.
 */
maxPayoutUsd: number, 
/**
 * Book too thin for the full size: the quote covers what is there.
 */
partial: boolean, };

export type NewsItem = { id: string, source: string, title: string, url: string, coins: Array<string>, 
/**
 * Unix ms.
 */
publishedAt: number, };

export type CalendarKind = "earnings" | "market_hours" | "resolution";

export type CalendarEvent = { id: string, kind: CalendarKind, title: string, symbols: Array<string>, 
/**
 * Unix ms. Date-only events (earnings, hours) = 00:00 UTC of that day.
 */
at: number, source: string, };

export type OrderSide = "buy" | "sell";

export type TimeInForce = "gtc" | "ioc" | "post_only";

export type OrderKind = { "type": "market", slippageBps?: number | null, } | { "type": "limit", price: string, tif: TimeInForce, } | { "type": "stop", triggerPrice: string, limitPrice?: string | null, };

export type Size = { "unit": "base", "value": string } | { "unit": "usd", "value": string };

export type TpSl = { triggerPrice: string, 
/**
 * Limit price once triggered; None = market (venue slippage default).
 */
limitPrice?: string | null, };

export type OrderRequest = { 
/**
 * Set by the app, unique per order. Used to reconcile after `Error::Unknown`.
 */
clientId: string, 
/**
 * Canonical symbol (perps) or market id (predictions).
 */
symbol: string, side: OrderSide, 
/**
 * Predictions only: Side::Yes / Side::No.
 */
outcome?: Side | null, kind: OrderKind, size: Size, reduceOnly: boolean, 
/**
 * Perps only; venue default when None.
 */
leverage?: number | null, 
/**
 * Perps only. Attached to the position this order opens. Fires on last trade price
 * (Pacifica default) or mark price (Phoenix).
 */
takeProfit?: TpSl | null, stopLoss?: TpSl | null, };

export type TwapRequest = { symbol: string, side: OrderSide, 
/**
 * Base units.
 */
size: string, minutes: number, reduceOnly: boolean, 
/**
 * Uneven time between slices.
 */
randomize: boolean, 
/**
 * Perps only; unchanged when None.
 */
leverage?: number | null, };

export type OrderStatus = "filled" | "partially_filled" | "open" | "pending" | "cancelled" | "rejected";

export type OrderResult = { clientId: string, venueOrderId: string | null, status: OrderStatus, filledSize: number, avgPrice: number | null, 
/**
 * On-chain venues.
 */
txSignature: string | null, 
/**
 * Rejection / info text for the toast.
 */
message: string | null, };

export type MarketRef = { venue: VenueId, 
/**
 * Canonical coin for perps, market id for predictions, mint for spot.
 */
symbol: string, };

export type SpotHit = { mint: string, symbol: string, name: string, image?: string, pool: string, dex: string, priceUsd?: number, liquidityUsd?: number, volume24hUsd?: number, poolCreatedAt?: number, };

export type TokenOverview = { market: Market, priceUsd: number, change24h?: number, fdvUsd?: number, marketCapUsd?: number, liquidityUsd?: number, volume24hUsd?: number, tokenCreatedAt?: number, launchpad?: LaunchpadState, coinId?: string, };

export type LaunchpadState = { graduationPct: number, completed: boolean, completedAt?: number, migratedPool?: string, curvePool?: string, };

export type Flag = "yes" | "no" | "unknown";

export type Top10Basis = "ex_pools" | "incl_pools" | "unknown";

export type TokenSafety = { mint: string, mintAuthority: Flag, freezeAuthority: Flag, honeypot: Flag, isNsfw?: boolean, devAddress?: string, devHoldingPct?: number, devSold: Flag, holders?: number, top10Pct?: number, top10Basis: Top10Basis, gtScore?: number, tokenAgeSecs?: number, liquidityUsd?: number, checkedAt: number, };

export type PoolType = "cpmm" | "clmm" | "dlmm" | "curve" | "other";

export type PoolInfo = { address: string, dex: string, name: string, baseMint: string, baseSymbol: string, quoteMint: string, quoteSymbol: string, priceUsd: number, reserveUsd?: number, fdvUsd?: number, volume24hUsd?: number, change24h?: number, txns24h?: Txns, createdAt?: number, feeFrac?: number, launchpad?: LaunchpadState, gtScore?: number, poolType?: PoolType, };

export type Txns = { buys: number, sells: number, buyers: number, sellers: number, };

export type PoolStats = { pool: string, windows: Array<PoolWindow>, at: number, };

export type PoolWindow = { window: string, buys: number, sells: number, buyers: number, sellers: number, buyUsd: number, sellUsd: number, };

export type LaunchKind = "launchpad_new" | "launchpad_graduated" | "dex_new";

export type LaunchEvent = { kind: LaunchKind, mint: string, name?: string, symbol?: string, pool?: string, fromPool?: string, dex?: string, at: number, };

export type GraduationRow = { pool: PoolInfo, graduationPct: number, completedAt?: number, };

export type PoolTrade = { tx: string, pool: string, side: OrderSide, priceUsd: number, amountBase: number, usd: number, trader: string, 
/**
 * Unix ms.
 */
at: number, };

export type Holder = { address: string, label?: string, pct: number, amount: number, usd?: number, isPool?: boolean, };

export type TokenHolders = { count?: number, top: Array<Holder>, distribution?: HolderDistribution, history: Array<CountPoint>, };

export type HolderDistribution = { top10: number, top11to20: number, top21to40: number, rest: number, };

export type CountPoint = { at: number, count: number, };

export type TopTrader = { address: string, label?: string, realizedPnlUsd: number, unrealizedPnlUsd: number, balance: number, avgBuyUsd?: number, avgSellUsd?: number, buys: number, sells: number, };

export type WalletHolding = { mint: string, symbol: string, name: string, amount: number, priceUsd?: number, valueUsd?: number, };

export type WalletHoldings = { totalValueUsd?: number, rows: Array<WalletHolding>, };

export type WalletPnl = { address: string, realizedUsd: number, unrealizedUsd: number, tokens: Array<WalletTokenPnl>, };

export type WalletTokenPnl = { mint: string, symbol: string, realizedUsd: number, unrealizedUsd: number, avgBuyUsd?: number, avgSellUsd?: number, boughtUsd: number, soldUsd: number, buys: number, sells: number, };

export type WalletTrade = { tx: string, pool: string, dex: string, kind: OrderSide, fromMint: string, toMint: string, fromAmount: number, toAmount: number, usd: number, at: number, anomalous: boolean, };

export type WalletTradesPage = { rows: Array<WalletTrade>, next?: string, };

export type IntervalSource = "venue" | "table" | "assumed";

export type DerivTicker = { exchange: string, symbol: string, coinId?: string, rwaId?: string, price: number, indexPrice?: number, basisCg?: number, fundingRate?: number, fundingApr?: number, intervalHours?: number, intervalSource?: IntervalSource, openInterestUsd?: number, volume24hUsd?: number, lastTradedAt?: number, };

export type DerivSnapshot = { at: number, exchange: string, symbol: string, fundingRate?: number, fundingApr?: number, openInterestUsd?: number, basisCg?: number, indexPrice?: number, price?: number, };

export type RefSource = "phoenix" | "pacifica" | "cg_index";

export type RwaQuote = { rwaId: string, name: string, assetType: string, mint: string, tokenSymbol: string, issuer?: string, tokenPriceUsd?: number, refPriceUsd?: number, refSource?: RefSource, premium?: number, marketOpen?: boolean, liquidityUsd?: number, volume24hUsd?: number, };

export type SectorMove = { id: string, name: string, marketCapUsd?: number, change24h?: number, volume24hUsd?: number, top3: Array<string>, };

export type Insight = { title: string, body: string, url?: string, at: number, };

export type CohortPool = { mint: string, curvePool?: string, pool: string, dex: string, createdAt: number, graduatedAt?: number, };

export type CohortPools = { recordedSince: number, pools: Array<CohortPool>, };

export type CoinRef = { id: string, symbol: string, name: string, image?: string, solanaMint?: string, };

export type SpotMoney = "usdc" | "sol";

export type SpotQuoteRequest = { mint: string, side: OrderSide, size: Size, slippageBps: number, 
/**
 * What a buy pays with and a sell pays out. Absent: USDC.
 */
money?: SpotMoney, 
/**
 * A buy that spends exactly this much of `money`; `size` is not used then.
 */
spend?: string, };

export type SpotQuote = { inMint: string, outMint: string, inAmount: number, outAmount: number, inUsd: number, outUsd: number, refPx: number, 
/**
 * All-in cost of the swap, USD.
 */
costUsd: number, 
/**
 * Jupiter's value, verbatim: display only, never used in math.
 */
priceImpactPct: string, routeLabel: string, quoteId: string, expiresAt: number, };

export type LpProtocol = "orca";

export type LpPosition = { protocol: LpProtocol, pool: string, positionId: string, lowerPx?: number, upperPx?: number, inRange?: boolean, amountBase: number, amountQuote: number, valueUsd?: number, feesUsd?: number, entryPx?: number, depositedUsd?: number, openedAt?: number, };

export type JournalEntry = { id: string, 
/**
 * Public key of the wallet that sent it.
 */
wallet?: string, at: number, venue: VenueId, market: MarketRef, side: OrderSide, size: number, fillPx: number, 
/**
 * 0 = not known.
 */
fee: number, preMid?: number, preMark?: number, orderId?: string, txSig?: string, blockTime?: number, quote?: SpotQuote, 
/**
 * Submit to the venue's answer (see `SentOrder`).
 */
latencyMs?: number, notes?: string, tags?: Array<string>, };

export type Schedule = { durationSecs: number, slices: number, 
/**
 * Each fire time moves by a random ±this % of the interval. 0 = off.
 */
jitterPct: number, 
/**
 * Random slice sizes (0.5–1.5× the even share).
 */
irregular: boolean, };

export type TwapSlice = "market" | "touch";

export type Fallback = "market" | "add_to_next";

export type Shape = "linear" | "cubic" | "exponential";

export type Curve = { shape: Shape, skew: number, };

export type AlgoKind = { "type": "chase", 
/**
 * Stop when the quote moves this far against the start quote ("Chase To").
 */
maxDistanceBps?: number | null, timeoutSecs?: number | null, } | { "type": "twap", schedule: Schedule, slice: TwapSlice, } | { "type": "chase_twap", schedule: Schedule, chasePct: number, 
/**
 * What happens to a slice's unfilled part when its chase ends. The last slice always
 * goes to market.
 */
fallback: Fallback, maxDistanceBps?: number | null, } | { "type": "swarm", lots: number, irregular: boolean, } | { "type": "scale_side", orders: number, 
/**
 * Gap from the quote to the nearest order.
 */
offsetBps: number, 
/**
 * From the nearest to the farthest order.
 */
rangeBps: number, priceCurve: Curve, sizeCurve: Curve, postOnly: boolean, } | { "type": "trail", distanceBps: number, };

export type AlgoSpec = { venue: VenueId, 
/**
 * Canonical perp symbol ("SOL").
 */
symbol: string, side: OrderSide, 
/**
 * Total, base units. Rounded down to the lot on start.
 */
size: string, reduceOnly: boolean, kind: AlgoKind, };

export type AlgoStatus = "running" | "paused" | "done" | "cancelled" | "failed";

export type Resting = { venueOrderId: string, clientId: string, price: string, size: string, 
/**
 * Filled so far (already counted in `AlgoState::filled`).
 */
filled: string, 
/**
 * Seen in an account snapshot: from then on, missing from the book = ask the venue.
 */
seen: boolean, 
/**
 * Unix ms; 0 when saved by an older Desk.
 */
placedAt: number, };

export type AlgoState = { id: string, spec: AlgoSpec, status: AlgoStatus, filled: string, avgPrice?: number | null, 
/**
 * Child orders sent; also the next child client-id sequence number.
 */
childOrders: number, slicesDone: number, resting?: Resting | null, 
/**
 * Scale Side orders still on the book, cancelled with the algo.
 */
ladder: Array<Resting>, 
/**
 * Chase start quote, kept so "Chase To" survives pause/resume.
 */
anchor?: string | null, 
/**
 * The stop this trail set on the venue, removed when the position closes. None while a
 * tighter one the user set protects the position.
 */
stop?: string | null, message?: string | null, 
/**
 * Unix ms.
 */
startedAt: number, updatedAt: number, };

export type RunSpec = { 
/**
 * Strategy file name in the strategies folder, without `.py`.
 */
strategy: string, markets: Array<string>, 
/**
 * "1m" | "5m" | "15m" | "1h" | "4h" | "1d".
 */
interval: string, 
/**
 * Unix seconds, inclusive.
 */
from: number, to: number, 
/**
 * Starting equity, USD.
 */
capital: number, 
/**
 * Added to every fill's price, against the trader.
 */
slippageBps: number, };

export type BacktestEvent = { "type": "fetching", market: string, done: number, total: number, } | { "type": "waiting", retryMs: number, } | { "type": "running", progress: number, } | { "type": "log", line: string, } | { "type": "done", summary: RunSummary, } | { "type": "cohort", done: number, total: number, } | { "type": "cohortDone", summary: CohortSummary, };

export type RunStatus = "done" | "failed" | "cancelled" | "timed_out";

export type RunSummary = { id: string, spec: RunSpec, 
/**
 * Unix ms.
 */
createdAt: number, status: RunStatus, stats?: BtStats, error?: BtError, };

export type BtStats = { netPnl: number, 
/**
 * Fraction: 0.12 = +12%.
 */
returnPct: number, cagr?: number, 
/**
 * Fraction of peak equity, positive.
 */
maxDrawdown: number, sharpe?: number, sortino?: number, winRate?: number, profitFactor?: number, trades: number, fees: number, 
/**
 * Positive = earned.
 */
funding: number, 
/**
 * Fraction of bars with a position open.
 */
exposure: number, };

export type BtTrade = { market: string, side: Side, size: number, 
/**
 * Unix s.
 */
entryTime: number, entryPrice: number, 
/**
 * Absent while still open at the end of the run.
 */
exitTime?: number, exitPrice?: number, 
/**
 * Net of fees and funding.
 */
pnl: number, fees: number, funding: number, liquidated: boolean, };

export type BtPoint = { 
/**
 * Unix s.
 */
time: number, equity: number, };

export type BacktestResult = { stats: BtStats, trades: Array<BtTrade>, equity: Array<BtPoint>, };

export type BtError = { message: string, line?: number, trace: string, };

export type BtTableGroup = "run" | "strategy" | "input";

export type BtTable = { file: string, name: string, group: BtTableGroup, 
/**
 * Data rows (lines after the header).
 */
rows: number, bytes: number, };

export type BtTableText = { csv: string, truncated: boolean, };

export type CohortSpec = { strategy: string, dexes: Array<string>, createdFrom: number, createdTo: number, 
/**
 * Each pool runs from its creation for this long.
 */
horizonSecs: number, interval: string, capital: number, slippageBps: number, maxPools: number, };

export type CohortSummary = { id: string, done: number, total: number, hitRate?: number, medianReturn?: number, meanReturn?: number, 
/**
 * Died: on the token's latest pool, no bar with volume in the window's last day.
 */
diedPct?: number, 
/**
 * Σ ceil(bars / 1000) over uncached ranges.
 */
estCredits: number, childRunIds: Array<string>, };

export type StrategyMode = "paper" | "live";

export type StrategyStatus = "running" | "paused" | "stopped";

export type StrategyLimits = { maxPositionUsd: number, maxDailyLossUsd: number, maxOrdersPerHour: number, leverage: number, 
/**
 * A stop on the venue this far (%) from the average entry. It works with Desk closed.
 */
stopLossPct?: number | null, };

export type StrategyFill = { 
/**
 * Unix ms.
 */
at: number, side: OrderSide, size: number, price: number, fee: number, 
/**
 * Closed by this fill, before fees. USD.
 */
pnl: number, };

export type StrategyRun = { id: string, mode: StrategyMode, status: StrategyStatus, 
/**
 * Why it paused or stopped, or what it is waiting for.
 */
message?: string, backtestId: string, spec: RunSpec, 
/**
 * Unix ms.
 */
startedAt: number, 
/**
 * Bars decided so far.
 */
bars: number, 
/**
 * Open time (unix s) of the last decided bar.
 */
lastBar: number, 
/**
 * Signed position the strategy last asked for.
 */
target: number, 
/**
 * Signed.
 */
position: number, avgPrice: number, 
/**
 * Last seen middle price.
 */
price: number, equity: number, pnl: number, 
/**
 * Since 00:00 UTC.
 */
dayPnl: number, fees: number, funding: number, closedTrades: number, 
/**
 * Newest first.
 */
fills: Array<StrategyFill>, limits?: StrategyLimits, 
/**
 * Paper: what is missing before it can go live; absent = ready.
 */
liveNeeds?: string, };

export type PairLegSpec = { venue: VenueId, 
/**
 * The venue's own symbol ("XAU" on Pacifica, "GOLD" on Phoenix).
 */
symbol: string, };

export type PairSpec = { long: PairLegSpec, short: PairLegSpec, 
/**
 * Base units per leg. Rounded down to the coarser lot of the two venues.
 */
size: string, 
/**
 * Capped at each venue's max. Phoenix margins cross-account, so there it only sizes the
 * free-margin check.
 */
leverage: number, maxSlippageBps: number, 
/**
 * Close both legs at an hour boundary once the funding spread turns against the pair.
 */
autoClose: boolean, 
/**
 * CoinGecko id resolved when the spot leg was picked; must match the spot market's.
 * Legs are also matched by symbol (`ALIASES`).
 */
coinId?: string | null, };

export type PairStatus = "opening" | "open" | "closing" | "closed" | "failed" | "unhedged";

export type PendingOrder = { clientId: string, 
/**
 * Adds to the leg (open), or takes from it (trim, close).
 */
isOpen: boolean, size: string, 
/**
 * The wallet's whole position in the leg's direction just before; None: unreadable.
 */
heldBefore: string | null, 
/**
 * Unix ms.
 */
at: number, };

export type PairLeg = { venue: VenueId, symbol: string, 
/**
 * What this pair holds on the venue now, base units.
 */
size: string, 
/**
 * Average entry of what is held.
 */
entry?: number | null, 
/**
 * USD, positive = received.
 */
fundingUsd: number, 
/**
 * True when `funding_usd` is the hourly estimate, not the venue's own payments.
 */
fundingEstimated: boolean, pending?: PendingOrder | null, };

export type PairState = { id: string, long: PairLeg, short: PairLeg, leverage: number, maxSlippageBps: number, autoClose: boolean, status: PairStatus, message?: string | null, 
/**
 * Orders sent so far; also the next client-id sequence number.
 */
orders: number, 
/**
 * Unix ms.
 */
openedAt: number, updatedAt: number, 
/**
 * Last hour boundary (unix ms) funding was accrued for.
 */
fundingHour: number, };

export type OrderOutcome = { result?: OrderResult, error?: ErrorDto, };

export type MoveOutcome = { result?: SentOrder, error?: ErrorDto, };

export type SentOrder = { 
/**
 * Without the time spent signing, which is where Touch ID waits for the user.
 * None when it was only confirmed later.
 */
latencyMs: number | null, 
/**
 * Spot swaps: network + priority fee. None = not known; venue fills carry their own fees.
 */
feeUsd: number | null, clientId: string, venueOrderId: string | null, status: OrderStatus, filledSize: number, avgPrice: number | null, 
/**
 * On-chain venues.
 */
txSignature: string | null, 
/**
 * Rejection / info text for the toast.
 */
message: string | null, };

export type SwapOutcome = "filled" | "pending" | "dropped";

export type SwapCheck = { quote: SpotQuote, 
/**
 * Unix ms.
 */
sentAt: number, txSignature: string, outcome: SwapOutcome, 
/**
 * With `Filled`.
 */
result: SentOrder | null, 
/**
 * Sent by a spot order or copy trading, not from the window.
 */
auto: boolean, };

export type WalletToken = { mint: string, amount: number, usd: number | null, };

export type ErrorKind = "network" | "timeout" | "http" | "rate_limited" | "rejected" | "geo_blocked" | "not_onboarded" | "auth" | "signer" | "decode" | "unknown" | "other";

export type ErrorDto = { kind: ErrorKind, message: string, 
/**
 * Venue code (`Rejected`) or HTTP status (`Http`).
 */
code?: string, retryAfterMs?: number, };

export type WalletKind = "none" | "key" | "watch_only";

export type WalletStorage = "file" | "keychain";

export type WalletStatus = { kind: WalletKind, pubkey?: string, 
/**
 * Pacifica agent key bound to the main wallet (trades sign with it).
 */
pacificaAgent?: string, 
/**
 * Linked Hyperliquid account (0x address); its API wallet key signs the trades.
 */
hyperliquid?: string, 
/**
 * Address of an API wallet made here that waits for approval on Hyperliquid.
 */
hyperliquidPending?: string, 
/**
 * Kind `none` only: a wallet still stored in the Keychain after Disconnect.
 * `wallet_create` ("Connect") reconnects it instead of making a new one.
 */
saved?: string, 
/**
 * With `saved`: `key` (Export works while disconnected) or `watch_only` (nothing to export).
 */
savedKind?: WalletKind, 
/**
 * Every wallet on this Mac, oldest first; the one in use is `active`.
 */
wallets: Array<WalletInfo>, 
/**
 * `keychain`: made before the encrypted file; the UI offers to move it (`wallet_migrate`).
 */
storage: WalletStorage, 
/**
 * The encrypted file has a password (unlock, export and confirm accept it).
 */
passwordSet: boolean, 
/**
 * Touch ID also opens the encrypted file.
 */
touchId: boolean, };

export type WalletCreated = { status: WalletStatus, phrase?: string, };

export type WalletInfo = { id: string, name: string, pubkey: string, kind: WalletKind, active: boolean, 
/**
 * Made here, and its recovery phrase was never confirmed nor its key exported.
 */
needsBackup: boolean, };

export type UpdateInfo = { version: string, 
/**
 * Plain text.
 */
notes?: string | null, };

export type UpdateStatus = { 
/**
 * False = this build has no update key and address: it never checks.
 */
configured: boolean, 
/**
 * Version running now.
 */
current: string, available?: UpdateInfo | null, };

export type HyperliquidCheck = { "state": "waiting" } | { "state": "linked", wallet: WalletStatus, expiresAt?: number | null, } | { "state": "other_account", account: string, } | { "state": "expired" } | { "state": "unusable" };

export type WalletBalances = { sol: number, usdc: number, };

export type TokenBalance = { amount: string, decimals: number, };

export type PriorityLevel = "off" | "auto" | "fast";

export type PriorityFee = { level: PriorityLevel, maxLamports: number, };

export type PhoenixFee = "low" | "normal" | "high";

export type VenueEquity = { venue: VenueId, equityUsd: number, uPnl: number, 
/**
 * When this venue's values were read (unix ms); older than the point's `time` while another
 * venue moved.
 */
at: number, };

export type VenueFlows = { venue: VenueId, 
/**
 * Deposits, withdrawals and transfers.
 */
transfers: Array<Transfer> | null, funding: Array<FundingPayment> | null, };

export type EquityPoint = { 
/**
 * Unix ms.
 */
time: number, totalEquityUsd: number, uPnl: number, venues: Array<VenueEquity>, };

export type OptionIv = { 
/**
 * Venue code, "26MAR27"; expires 08:00 UTC that day.
 */
expiry: string, strike: number, isCall: boolean, 
/**
 * Yearly, as a fraction.
 */
iv: number, 
/**
 * USD price of the coin for this expiry.
 */
forward: number, };

export type LossLimit = { 
/**
 * None = no limit.
 */
limitUsd?: number | null, pnlUsd: number, 
/**
 * Reached today: only closing trades go through.
 */
locked: boolean, 
/**
 * Unix ms.
 */
resetsAt: number, 
/**
 * Unix ms; set when Desk wasn't open around 00:00 UTC, so open positions count from here.
 */
countedSince?: number | null, 
/**
 * Venues the last check couldn't read.
 */
unread: Array<VenueId>, 
/**
 * Close everything when the limit is hit.
 */
flatten: boolean, 
/**
 * The saved limit was lost: opening trades wait until the user sets it again.
 */
unreadable: boolean, };

export type DeadManStatus = { 
/**
 * None = off.
 */
minutes?: number | null, 
/**
 * Quitting leaves it running too.
 */
onQuit: boolean, 
/**
 * Unix ms: when the orders go unless Desk renews it. None = not set on the venue now.
 */
cancelsAt?: number | null, 
/**
 * Why it doesn't work right now.
 */
problem?: string | null, };

export type PanicKind = "cancel" | "close" | "flatten";

export type PanicReport = { done: Array<string>, left: Array<string>, 
/**
 * Desk is locked or may not sign: nothing was sent.
 */
refused: boolean, };

export type PanicAsk = { id: string, reason: string, orders: Array<[VenueId, OrderRequest]> | null, };

export type TelegramStatus = { 
/**
 * Who alerts go to; None = not connected.
 */
chat?: string | null, 
/**
 * That chat may send commands.
 */
commands: boolean, 
/**
 * Why commands don't arrive right now.
 */
problem?: string | null, };

export type OwnRpc = { address: string | null, };

export type SpotOrderKind = "buy_below" | "sell_above" | "stop_loss";

export type SpotOrderStatus = "waiting" | "sending" | "unknown" | "filled" | "failed" | "cancelled";

export type SpotOrderRequest = { mint: string, ticker: string, kind: SpotOrderKind, 
/**
 * USD per token.
 */
price: number, 
/**
 * USDC or SOL to spend; tokens to sell.
 */
amount: string, money: SpotMoney, slippageBps: number, fee: PriorityFee, };

export type SpotOrder = { id: string, status: SpotOrderStatus, 
/**
 * Why it hasn't acted, or how it ended.
 */
note: string | null, 
/**
 * The swap it was sent as; saved before the send.
 */
quoteId: string | null, filledSize: number | null, avgPrice: number | null, 
/**
 * Unix ms.
 */
createdAt: number, updatedAt: number, 
/**
 * Swaps that failed without moving anything.
 */
fails: number, mint: string, ticker: string, kind: SpotOrderKind, 
/**
 * USD per token.
 */
price: number, 
/**
 * USDC or SOL to spend; tokens to sell.
 */
amount: string, money: SpotMoney, slippageBps: number, fee: PriorityFee, };

export type CopySource = "solana" | "hyperliquid";

export type CopySize = { "type": "fixed", "value": number } | { "type": "percent", "value": number };

export type CopyConfig = { source: CopySource, address: string, name: string, size: CopySize, 
/**
 * USD. Perps count with their full size, not their margin.
 */
maxTradeUsd: number, 
/**
 * USD a day (UTC), across new trades.
 */
maxDayUsd: number, 
/**
 * USD in copied trades that are still open, at what they cost.
 */
maxOpenUsd: number, 
/**
 * How far the price may be from theirs, percent.
 */
maxDriftPct: number, slippageBps: number, 
/**
 * Also copy their sells and closes.
 */
copyExits: boolean, 
/**
 * Mints, tickers or coins never bought.
 */
blocklist: Array<string>, 
/**
 * Priority fee of the swaps.
 */
fee: PriorityFee, };

export type CopyStatus = "skipped" | "sending" | "copied" | "failed" | "unknown";

export type CopyEntry = { id: string, followId: string, 
/**
 * Unix ms of their trade.
 */
at: number, 
/**
 * "Buy BONK", "Close SOL long".
 */
what: string, 
/**
 * Of Desk's own trade.
 */
usd: number | null, status: CopyStatus, note: string | null, 
/**
 * Mint or coin.
 */
symbol: string, 
/**
 * It opens or adds.
 */
opens: boolean, 
/**
 * Perps: long side. Spot: always.
 */
long: boolean, 
/**
 * Quote id of the swap, or client id of the order.
 */
orderId: string | null, };

export type CopyFollow = { id: string, config: CopyConfig, on: boolean, spentTodayUsd: number, openUsd: number, 
/**
 * Why their trades can't be read right now.
 */
problem: string | null, };

export type CopyState = { follows: Array<CopyFollow>, 
/**
 * Newest first.
 */
log: Array<CopyEntry>, };

export type SecurityMode = { "mode": "every_trade" } | { "mode": "session", minutes: number | null, };

export type SessionStatus = { unlocked: boolean, lockAt?: number, };

export type Merged = "merged";

export type BookVenue = VenueId | Merged;

export type Sub = { "type": "ticker", venue: VenueId, symbol: string, } | { "type": "book", venue: BookVenue, symbol: string, depth?: number, venues?: Array<VenueId>, } | { "type": "candles", venue: VenueId, symbol: string, interval: string, } | { "type": "trades", venue: VenueId, symbol: string, } | { "type": "pool_stats", pool: string, } | { "type": "launches" };

export type StreamEvent = { "type": "ticker", "data": Ticker } | { "type": "book", "data": BookUpdate } | { "type": "candle", "data": CandleUpdate } | { "type": "trades", "data": TradesUpdate } | { "type": "account", "data": VenueAccount } | { "type": "status", "data": StatusUpdate } | { "type": "desk", "data": Desk } | { "type": "algo", "data": AlgoState } | { "type": "pair", "data": PairState } | { "type": "pool_stats", "data": PoolStats } | { "type": "launch", "data": LaunchEvent };

export type BookUpdate = { marketId: string, book: Book, };

export type CandleUpdate = { marketId: string, interval: string, candle: Candle, };

export type TradesUpdate = { marketId: string, trades: Array<Trade>, };

export type StatusUpdate = { venue: VenueId, status: VenueStatus, };
