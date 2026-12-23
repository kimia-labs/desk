# Kimia Desk

**One desktop terminal for every kind of Solana trader.** Perps, spot, prediction markets,
memecoins and LPs in a single keyboard-driven, non-custodial macOS app, with CoinGecko market and
on-chain data and a backtester to test ideas before risking a dollar.

> Built for CoinGecko x Superteam, Trading track (from `v1/cg`, commit `c5e3ba7` onward).

![Kimia Desk](landing/public/desk-app.webp)

---

## The problem

Active traders on Solana juggle a browser tab per venue: one for each perps DEX, another for
prediction markets, a charting site, a news feed and a spreadsheet for backtests. Every venue has
its own UI, its own order flow and its own wallet popup. Liquidity and information are split, and
nothing lets you ask "would this idea have worked?" without writing your own data pipeline.

## What we built

Kimia Desk is a native trading terminal (Tauri + Rust + React) that puts those venues behind one
model:

- **Unified trading across venues.**
  - Pacifica perps, Phoenix perps and Jupiter Prediction share one order ticket, one positions
    view, one account summary and one merged order book.
  - Orders: market (with slippage), limit (GTC / IOC / post-only), stop-limit and stop-market.
    Orders can be sized in base units or USD.
  - Prediction markets are traded through Jupiter, with Polymarket supplying book, trades and
    history.
- **Execution algos, venue-agnostic.**
  - Chase, TWAP, Chase-TWAP, Swarm and Scale.
  - Algos underfill rather than overfill.
  - Saved algos come back paused; only the user resumes them.
- **Boards, not pages.**
  - Drag-and-drop grids of 25+ widgets: chart, DOM ladder, orderbook, tape, aggregated trades,
    funding, open interest, liquidations, screener, watchlist, event explorer, news and calendar,
    a trading CLI, and more.
  - Switch boards with tabs, `⌘1–9` or `⌘K`.
  - Hotkeys for trading, plus a panic menu to cancel all orders or close all positions across venues
    (`⌘⇧X` / `⌘⇧F`).
- **Built-in backtester (Python, PyneCore).** Open the Backtest window and:
  - **Write a strategy** in a CodeMirror Python editor, with a real language server
    (completion, hover, diagnostics).
  - **Pick settings:** markets, interval, range, capital and slippage.
  - **Run it:** candles and funding are pulled from the venues themselves. The bundled Python
    runtime simulates the strategy with **venue fees, funding payments and liquidation**.
  - **Read the results:**
    - an equity "funnel" with drawdowns highlighted;
    - trades by outcome;
    - every trade drawn on the candle chart;
    - full stats: Sharpe, Sortino, CAGR, profit factor, exposure and more.
  - **Data tab:** every run's trades, equity and market data as sortable tables.
    - Strategies can add their own: `kimia.table("signals", df)` saves a pandas DataFrame, and
      `kimia.row("signals", rsi=r)` adds one row per bar.
    - One click opens any table in Numbers or Excel.
  - **Starter strategies:** SMA cross, RSI reversion, Bollinger breakout, funding carry,
    MACD trend, Donchian breakout and Supertrend.
  - **Sandboxing:** strategies run sandboxed, with no network access.

## Built for CoinGecko x Superteam

Everything below landed after `c5e3ba7`. CoinGecko widgets show a "Data by CoinGecko" footer.

- **Spot tokens by mint.** Paste a mint to load a `{SYMBOL}-SPOT` market on venue `solana`:
  live 1s/1m candles, price, FDV, liquidity, age, safety badge. Spot watchlist tab and search.
- **Token safety.** Mint/freeze authorities, top-10 holders ex-pools, dev sold, liquidity, each
  with its source.
- **Pre-trade check** in the ticket: risk change (ΔVaR), all-in cost from a live Jupiter quote,
  max size.
- **Jupiter swap** from the ticket, plus a **Best price** widget (pool prices vs the Jupiter route).
- **Portfolio.** Unified period PnL and spot table, **Execution** report (real slippage vs fair
  price, bps and USD), **Journal** (spot FIFO PnL, notes), **Risk** (VaR 95/99 with coverage,
  exposure, stress tests such as SOL -20%).
- **Perps.** Funding monitor across CoinGecko perp venues, basis monitor (perp vs index and
  on-chain spot), liquidation watch, funding-rate arbitrage with a spot long leg via Jupiter.
- **Memecoins / launchpads.** Launch feed across Solana launchpads, graduation radar, holders,
  smart money, wallet tracker, whale alerts, buy/sell pressure, Trending pools, Virtuals.
- **LPs.** LP planner (IL + fees) with pool comparison, LP positions (Orca: fees, range).
- **Markets.** Sector heatmap, spot screener, CoinGecko news, tokenized stock (RWA) premium.
- **Alerts.** Price, funding, whale, launch and liquidation rules; toast + history, 60 s dedupe.
- **Board presets:** Trade (one screen, the first-run board), Token, Risk, Discover, LP.
- **Backtests** on any Solana spot token (dead ones included) from CoinGecko candles, and cohort
  backtests over recorded launches.

## How CoinGecko API is used

All CoinGecko traffic goes through `desk-server`. The key (`CG_API_KEY`) stays in `server/.env`;
the app never sees it. Budget target: 40 credits/min or less per board. Widgets poll through one
shared hook that pauses while the app is hidden.

| Endpoint | Used for | Credits |
|---|---|---|
| `/onchain/networks/solana/tokens/{mint}/{info,pools,top_holders}`, `tokens/multi/{mints}` | spot load, safety, holders, RWA | 1 / call, cached |
| `/onchain/search/pools`, `/onchain/networks/solana/pools/{pool}` | token search, pool lookup | 1 / call |
| `/onchain/networks/solana/pools/multi/{pools}` | ticker poller, pool stats | 1 / call, batched |
| `/onchain/networks/solana/pools/{pool}/ohlcv/{tf}` | charts, spot backtests | 1 / page |
| `/onchain/networks/solana/pools/{pool}/trades` | tape, whale alerts, buy/sell pressure | 1 / 10 s poll |
| `/onchain/networks/solana/new_pools` | launch recorder (cohorts) | 1 / call |
| `/onchain/pools/megafilter` | launch feed, graduation radar | 1 / call |
| `/onchain/networks/solana/trending_pools` | Trending | 1 / call |
| `/onchain/networks/solana/wallets/{addr}/trades` | dev sold, wallet tracker | 1 / call |
| `/onchain/wallets/{addr}/balances`, `/onchain/wallets/{addr}/pnl` | spot holdings, wallet PnL, risk | 1 / call, cached |
| `/derivatives`, `/derivatives/exchanges/{id}` | funding monitor, basis, RWA reference | 1 / call |
| `/coins/list`, `/coins/{id}`, `/coins/categories` | coin lookup, sector heatmap | 1 / call |
| `/news` | news feed | 1 / call |
| `/key` | remaining credits, sets the daily budget | rare |
| WebSocket `OnchainTrade`, `OnchainOHLCV` | live trades and candles | 0.1 / message |

- At most 2 live streams per type; the rest fall back to 10 s polling.
- Server paces requests (`CG_RPM`) and caps credits per UTC day (`CG_DAILY_CREDITS`).
- CoinGecko data never blocks trading: nothing on the order path awaits a CoinGecko call. The one
  exception is the opt-in quick buy on feed rows, which checks token safety first.

## How Solana is used

- **Jupiter swap.** Spot orders are Jupiter swaps signed on-device. Before signing, the app
  checks the tx (one Jupiter instruction with the quoted output mint, amounts and the slippage you
  chose; a priority fee within your cap; setup instructions pay only the user), then simulates it.
- **Wallet reads.** Spot holdings and PnL come from CoinGecko wallet endpoints via desk-server;
  swaps are simulated and confirmed through your Solana RPC.
- **LP reads.** Orca Whirlpool positions, fees and range, read on-chain.
- **Spot tokens by mint.** Any Solana mint becomes a tradable `{SYMBOL}-SPOT` market.

## Security model: your keys never leave your Mac

- **Non-custodial.** The app signs locally. The optional backend relays market data only: it holds
  no keys and places no orders.
- **Key storage.** Keys live in an encrypted vault, unlocked by password or Touch ID.
  - Touch ID can be asked once per session or before every trade.
  - Approvals, deposits, withdrawals and key export always prompt.
- **Wipes.** Keys are wiped from memory on sleep, screen lock and quit.
- **Prediction orders.** Jupiter Prediction transactions are verified and simulated before the
  app signs only the user's slot.
- **Privacy.** No telemetry or analytics. desk-server sees the markets and wallets you look up, and your own address for holdings and PnL, never keys
  or orders. Hide balances masks amounts, LP included.
- **Secure Enclave wrapping** is designed in for signed release builds. Dev builds use a weaker
  Keychain + Touch ID fallback.

## Architecture

```
 ┌──────────────────────────── Kimia Desk (macOS, Tauri 2) ────────────────────────────┐
 │  React 19 UI: boards · widgets · order ticket · backtest window (CodeMirror + LSP)  │
 │                │ Tauri commands / channels (types generated from Rust via ts-rs)   │
 │  Rust core:    engine (unified account, merged book, algo runner)                  │
 │                venues: pacifica · phoenix · jup-predict (+ polymarket data)        │
 │                signer (vault + Touch ID) · news/calendar · backtest runtime        │
 │                bundled CPython 3.13 + PyneCore + pandas  (sandboxed, no network)   │
 └────────────────┬────────────────────────────────────────────────────┬──────────────┘
                  │ signed orders / txs (direct to venues)              │ market data
                  ▼                                                     ▼
      Pacifica · Phoenix (Solana) · Jupiter Prediction        desk-server (optional)
                                                              one upstream feed per venue,
                                                              fan-out WS, cached REST,
                                                              candles in Postgres
```

| Path | What it is |
|------|------------|
| `crates/model` | Shared types, `Venue` and `Signer` traits |
| `crates/wire` | Stream protocol + per-tick batching (app and server) |
| `crates/engine` | Unified account, merged order book, venue supervisor, algos |
| `crates/pacifica` | Pacifica perps: REST/WS data, ed25519-signed orders, agent keys |
| `crates/phoenix` | Phoenix perps: Solana v0 transactions, priority fees |
| `crates/jup-predict` | Jupiter Prediction trading (market orders, verified txs) |
| `crates/polymarket` | Read-only Polymarket data (metadata, book, trades) |
| `crates/news` | RSS / CryptoPanic news, earnings and event calendar |
| `crates/signer` | Encrypted vault, Touch ID sessions, memory wipe |
| `crates/backtest` | Data fetch, sandboxed Python runs, run store, Python LSP |
| `server/` | desk-server: non-custodial market-data relay (axum, Postgres) |
| `client/` | Tauri app: React UI in `src/`, Rust shell in `src-tauri/` |
| `client/src-tauri/python/kimia_bt` | Backtest engine on PyneCore: fees, funding, liquidation, stats |
| `infra/` | Terraform + Ansible for desk-server on AWS |
| `landing/` | Marketing site (Next.js) |

## Tech stack

- **Core:** Rust 2024 edition (toolchain 1.97), Tauri 2, tokio, axum.
- **UI:** React 19, Vite 8, TypeScript 6, Tailwind 4, zustand, Radix/shadcn.
- **Charts and editor:** `@luxalgo/vela` charts, CodeMirror 6 with a Python LSP
  (jedi-language-server).
- **Backtesting:** CPython 3.13 (python-build-standalone), PyneCore 6.16, numpy, pandas.
- **Package manager:** bun.

## Run it

Requirements:
- macOS on Apple Silicon;
- Rust (pinned by `rust-toolchain.toml`);
- bun;
- a CoinGecko Pro API key for the CoinGecko features.

**1. desk-server** (holds the CoinGecko key):

```bash
cp server/.env.example server/.env
# edit server/.env: CG_API_KEY=<your CoinGecko Pro key>, SOLANA_RPC_URL=<your RPC>
cargo run -p desk-server            # listens on 127.0.0.1:8080
```

Never commit `server/.env` or paste the key anywhere; it is git-ignored. Unset `CG_API_KEY` =
CoinGecko features off.

**2. App:**

```bash
cp client/.env.example client/.env   # VITE_DESK_SERVER_URL=http://localhost:8080
cd client
bun install
bun tauri dev
```

In the app, set **Settings → Advanced → Data source** to **Server**. A Server URL saved there
wins over `VITE_DESK_SERVER_URL`.

**DMG.** A release DMG bakes in `VITE_DESK_SERVER_URL` at build time; point it at your own
server under Settings → Advanced → Server URL.

Optional extras:

```bash
# backtests need the bundled Python runtime (one-off, ~1 min)
client/src-tauri/scripts/build-python.sh
# then point dev builds at it
DESK_PYTHON=$PWD/client/src-tauri/resources/python/bin/python3 bun tauri dev   # from client/

# server with Postgres candle history
cd server && docker compose up --build
```

**Release.** Push a `v*` tag to build a signed, notarized DMG (see `docs/release.md`). The tag
triggers `.github/workflows/release.yml`.

## Tests

```bash
# Rust: core crates + server, then the app
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cargo test --manifest-path client/src-tauri/Cargo.toml

# UI
cd client
bunx tsc --noEmit && bun test

# backtest engine (after build-python.sh)
cd client/src-tauri/python
../resources/python/bin/python3 -I -B -m unittest discover -s tests -t .
```

- CI runs all of them (`.github/workflows/ci.yml`).
- **Live-network tests** are `#[ignore]` and opt-in (`-- --ignored`); CoinGecko ones read
  `CG_API_KEY` from the env.
- **Surfpool swap tests** (Jupiter spot, multi-leg spot leg) run on a mainnet fork with throwaway
  keys: `surfpool start --network mainnet --no-tui --skip-blockhash-check`, then
  `SURFPOOL_RPC=http://127.0.0.1:8899 cargo test --manifest-path client/src-tauri/Cargo.toml surfpool -- --ignored --test-threads=1`.
  Needs surfpool >= 1.10.0 (1.2.0 can't load SBPF v3 programs like Jupiter v6).

## Demo flow (3 minutes)

1. **Token preset.** Paste a mint: spot chart with live 1s/1m candles, price, FDV, liquidity,
   age, safety badge.
2. **Safety panel.** Authorities, top-10 holders ex-pools, dev sold, liquidity, each with its
   source.
3. **Ticket.** Type a size: pre-trade check shows ΔVaR, all-in cost from a live Jupiter quote,
   max size.
4. **Swap.** Tiny swap, confirmed tx.
5. **Portfolio → Execution.** That swap's slippage in bps and USD; the Journal row.
6. **Portfolio → Risk.** VaR 95/99 with coverage, exposure, stress "SOL -20%".
7. **Backtest** a spot token (a dead one too) on CoinGecko candles.
8. "Data by CoinGecko" footer on every CoinGecko widget.

## What's next

- **Market-data cache** so reruns skip refetching candles.
- **Strategy agents.** An in-app AI assistant for writing strategies was prototyped and parked
  for this version.
- **Live mode.** Run a backtested strategy live, with the same risk limits.
- **More venues.** More perps and prediction venues behind the same `Venue` trait.

## Credits

- **Market and on-chain data:** [CoinGecko](https://www.coingecko.com) (Data by CoinGecko).
- **Swaps:** [Jupiter](https://jup.ag).
- **Backtesting:** powered by [PyneSys](https://pynesys.io) (PyneCore, Apache-2.0).
- **Third-party notices:** see `NOTICE`.
