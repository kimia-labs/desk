# Kimia Desk

**One desktop terminal for Solana perps and prediction markets.** Trade Pacifica and Phoenix perps
and Jupiter Prediction markets from a single keyboard-driven, non-custodial macOS app, and test
strategies against real venue data before risking a dollar.

> Hackathon track: perps + prediction markets. Branch: `hack/perps-pred`.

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
  - **Starter strategies:** SMA cross, RSI reversion, Bollinger breakout and funding carry.
  - **Sandboxing:** strategies run sandboxed, with no network access.

## Security model: your keys never leave your Mac

- **Non-custodial.** The app signs locally. The optional backend relays market data only: it holds
  no keys and places no orders.
- **Key storage.** Keys live in an encrypted vault, unlocked by password or Touch ID.
  - Touch ID can be asked once per session or before every trade.
  - Approvals, deposits, withdrawals and key export always prompt.
- **Wipes.** Keys are wiped from memory on sleep, screen lock and quit.
- **Prediction orders.** Jupiter Prediction transactions are verified and simulated before the
  app signs only the user's slot.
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
- bun.

```bash
# desktop app (dev)
cd client
bun install
bun tauri dev

# backtests need the bundled Python runtime (one-off, ~1 min)
client/src-tauri/scripts/build-python.sh
# then point dev builds at it
DESK_PYTHON=$PWD/client/src-tauri/resources/python/bin/python3 bun tauri dev   # from client/

# optional market-data server
cargo run -p desk-server            # or: cd server && docker compose up --build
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

- **Counts:** roughly 390 Rust tests, 210+ UI tests and 19 Python engine tests. CI runs all of
  them (`.github/workflows/ci.yml`).
- **Live-network tests** live in `crates/*/tests/live.rs` and are opt-in.

## Demo flow

1. **Board.** Open the default board: chart, book, ticket and positions across Pacifica and
   Phoenix.
2. **Prediction.** Open the Event explorer, pick a Jupiter Prediction market, then buy YES from
   the same ticket.
3. **Algo.** Start a TWAP on a perp, then watch the Algos widget fill it slice by slice.
4. **Backtest.**
   - Open Backtest, load `rsi_reversion` and run it on BTC for 90 days.
   - Check the drawdown funnel, then the trades on the chart in the Trades tab.
   - In the Data tab, open the trades in Numbers.
5. **Iterate.** Tweak a parameter and run it again, side by side via compare.

## What's next

- **Market-data cache** so reruns skip refetching candles.
- **Strategy agents.** An in-app AI assistant for writing strategies was prototyped and parked
  for this version.
- **Live mode.** Run a backtested strategy live, with the same risk limits.
- **More venues.** More perps and prediction venues behind the same `Venue` trait.

## Credits

- **Backtesting:** powered by [PyneSys](https://pynesys.io) (PyneCore, Apache-2.0).
- **Third-party notices:** see `NOTICE`.
