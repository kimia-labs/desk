# Kimia Desk handoff (2026-12-08)

Kimia Desk is a macOS Tauri trading terminal for Pacifica + Phoenix perps and Jupiter Predict.
Stack: Rust workspace (`crates/*`, `server/`, `client/src-tauri`) + React 19 / Tailwind 4 / shadcn
UI (`client/src`). Read this whole file before touching anything; if you use Claude Code, point it
at this file first.

## 1. Where things are

| What | Where |
|---|---|
| Live app code, tested with real funds | `main` (last commit `f215a3c`), all pushed, nothing pending |
| Backtest window UI (unfinished) | branch `feat/backtest-ui`: **independent of `main` on purpose**. Based on `5d9c474` + the backtest engine + UI work. Do **not** merge `main` into it while working; only merge at the very end, via PR, when the owner says so |
| This file + reference design | `HANDOFF.md`, `docs/backtest-ui-reference.jpg` (on `feat/backtest-ui`) |

So the branch does NOT have main's newer fixes (funds dialog, leverage dialog, chart scroll-back,
Phoenix error mapping: section 4). That's expected. Expect conflicts at final merge in
`client/src-tauri/src/{commands,lib}.rs`, `client/src/data/{source,tauri}.ts` (both sides only
add lines: keep both), and backtest files both sides touched (`crates/backtest/src/{lib,store}.rs`,
`backtests.rs`, `mockBacktest.ts`, `python/requirements.txt`, `build-python.sh`: take the
branch's version).

Checks on `feat/backtest-ui` at handoff: `bunx tsc --noEmit` clean, `bun test` 207 pass,
`cargo check` (workspace + `client/src-tauri`) clean.

Work in the worktree `desk/wt-backtest-ui` (or a fresh clone on `feat/backtest-ui`). Never edit
`desk/main`: the owner tests with real funds there.

## 2. Ground rules (the owner's, non-negotiable)

- **bun only** for JS (never npm / npx / pnpm / yarn).
- **No commit / push / PR without asking the owner.**
- **Never send a mainnet transaction, place an order, deposit or withdraw yourself.** Building or
  *simulating* unsigned txs is fine (see `crates/phoenix/tests/live.rs`). Real-money tests are the
  owner's job.
- Never read, print or ask for private keys / `*.env` / wallet files. The server is non-custodial:
  no keys, no signing, secrets only from env / Secrets Manager.
- No `terraform plan/apply` against AWS.
- When someone is testing on a checkout, don't edit it: work in a git worktree.
- Don't hot-reload: stop `bun tauri dev` while editing, then do a fresh build before looking at the
  app.
- Claude users: edit source with the Edit/Write tools (no `sed -i` / heredoc / python string
  edits); keep `tasks/todo.md` updated if you have it; terse replies.

## 3. Running the stack

```bash
# server (Docker: desk server + Postgres) → http://localhost:8080/health
cd server && docker compose up -d --build server

# one-time: bundled Python for backtests (~55 MB download, hash-pinned)
client/src-tauri/scripts/build-python.sh

# app (dev). Rerun build-python.sh after editing client/src-tauri/python/kimia_bt (it's copied in)
cd client && bun install
DESK_PYTHON=$PWD/src-tauri/resources/python/bin/python3 bun tauri dev
```

Checks: `cd client && bunx tsc --noEmit && bun test`; `cargo fmt --all -- --check`;
`cargo clippy --workspace --all-targets -- -D warnings` and the same inside `client/src-tauri`
(separate workspace); `cargo test -p <crate>`. Live read-only probes:
`cargo test -p desk-phoenix --test live -- --ignored --test-threads=1`.

"Secure Enclave unavailable" in the dev log is expected (needs the signed app's keychain group).

## 4. Pending on `main`: real-money tests (owner does them)

1. **Activate Phoenix.** The wallet is ~0.0012 SOL short: activation needs 0.0279 SOL (rent + fees),
   so top up ~0.005 SOL, then Activate Phoenix (ticket CTA or Settings → Venues). The app now says
   "Not enough SOL: needs X, wallet has Y" instead of `custom program error 1`.
2. **Deposit USDC to Phoenix** and watch the dialog: Approve → Sent and confirmed (Solscan link) →
   Credited. A never-activated wallet now gives "not activated" + an Activate button.
3. **Withdrawals**: Pacifica and Phoenix withdraw not yet tried live (Pacifica deposit worked).
4. Check in the real app: chart scroll-back (pan left loads older candles; watch for flicker or the
   view jumping), Adjust leverage dialog, Positions table, account menu → venue card dialog, ticket
   "No funds · Deposit" at $0.

Known gaps: Isolated / Unified margin modes aren't supported (isolated-only markets are blocked).

### What changed today on `main` (for orientation; not on `feat/backtest-ui`)
- Funds: one `overlays/FundsDialog.tsx` (Phoenix USDC/SOL + Pacifica USDC, both ways, step states,
  `lib/funds.ts` logic + tests), opened via `openFunds(venue, dir)` (`store/ui.ts`). Pacifica
  deposit is live (Rust `pacifica_deposit` → Phoenix's simulate → sign → send → confirm path).
- Wallet SOL/USDC in totals: `walletBalances` + `useTotalUsd` / `useWalletUsd` in `store/account.ts`.
- Phoenix errors: `tx::map_sim_error` maps "DynamicTrader header is too small" → `NotOnboarded` and
  "insufficient lamports X, need Y" → `insufficient_sol` with amounts. `ErrorDto.message` for
  rejections is now the venue's sentence only (code stays in `code`).
- Ticket: `widgets/order-ticket/LeverageField.tsx` (chip → Adjust leverage dialog, 1..market max,
  whole numbers; also in the Bracket form), deposit CTA, slider fixes.
- Chart: `widgets/chart/provider.ts` `deeperBars` + `ChartPane.tsx` deepen history on pan
  (Vela has no paging: `setMarket({ bars })` ×2, cap 9000, server allows 10k bars/request).

## 5. The open task: Backtest window UI (branch `feat/backtest-ui`)

### Engine (done; on both `main` and the branch)
- `crates/backtest`: fetches candles/funding per run via the venue crates, writes a run folder,
  spawns `python -I -B -u -X utf8 -m kimia_bt <dir>` under `sandbox-exec` (network denied),
  10 min timeout, Cancel kills the process group, keeps the newest 50 runs.
- `client/src-tauri/python/kimia_bt`: PyneCore 6.16.3 + maker/taker fees, slippage, hourly funding,
  maintenance-margin liquidation, multi-market via `request.security("VENUE:SYM", …)`, stats,
  error line. 4 templates seeded on first use. 17 unittest + live Rust test.
- App commands: `backtest_run(spec, channel)`, `backtest_cancel`, `backtest_runs`,
  `backtest_result`, `strategies`, `strategy_read/write/delete`, `strategy_open_external`,
  `strategy_watch/unwatch`, `backtest_window_open` (window label `backtest`,
  URL `index.html?window=backtest`). TS in `data/source.ts`, `tauri.ts`, `mockBacktest.ts`.
- Packaging: `build-python.sh` → `src-tauri/resources/python` (gitignored), bundled via
  `tauri.release.conf.json`; ci/release workflows updated; root `NOTICE`.

### Built so far on the branch (phases 1–2, not yet seen in the real app)
- `client/src/main.tsx`: `?window=backtest` → lazy `BacktestApp` (main bundle doesn't load
  CodeMirror). Entry points: Backtest (flask) button in `shell/TopNav.tsx` + "Open backtest" in the
  command palette. These touch shared UI files: tell whoever owns the main UI at merge.
- `client/src/backtest/`:
  - `BacktestApp.tsx`, `useBacktest.ts` (zustand store), `math.ts` + `math.test.ts`, `Pills.tsx`;
  - `editor/`: `Editor.tsx` (CodeMirror 6 + Python), `lsp.ts` (LSP client over Tauri), `theme.ts`,
    `EditorPane.tsx`, `StrategyMenu.tsx` (new from template / rename / delete), `RunBar.tsx`;
  - `results/`: `Header.tsx`, `StatusRows.tsx`, `EquityCard.tsx`, `TradesCard.tsx`, `TradesTab.tsx`,
    `ResultsPane.tsx`, `Card.tsx`, `Composer.tsx` (UI only: send is disabled until the agent lands).
- Python language server: `crates/backtest/src/lsp.rs` (spawns jedi-language-server from the bundled
  Python, `env_clear`, stdio framing ↔ Channel) + `tests/lsp_live.rs`; commands `lsp_start(channel)`
  / `lsp_send(message)`; TS `lspStart` / `lspSend` (mock rejects).
- Deps added: `codemirror`, `@codemirror/{lang-python,lsp-client,merge,commands,language,state,view}`,
  `@lezer/highlight`; Python: jedi-language-server 0.47.0 + pinned deps with hashes in
  `client/src-tauri/python/requirements.txt`.
- **⚠ Verify before bundling:** `lazy-importer==0.1.0` was pinned as a dependency. It isn't an
  obvious jedi-language-server dependency: confirm it's genuinely required (and the right
  package, not a look-alike) before shipping; remove it if not.
- Not verified: the real app (was never launched), the LSP end to end in Tauri, run history /
  compare, a mock-browser visual check at 900 / 1280 px.

### Target design (owner-approved)
Reference: `docs/backtest-ui-reference.jpg`. The owner wants it "exactly like this", with desk
colours and graphs adapted to backtests.
- Window 1280×820 (min 900×600). **Editor left, results right (~560 px).**
- Left: strategy picker, "Open in VS Code", save state; CodeMirror with highlighting + LSP
  completion / hover / signatures / diagnostics; failed-run line marked; agent edits shown as an
  accept/reject diff (`@codemirror/merge`). Run bar: markets (first = traded, fees read-only from
  `Market.costs`), interval, range 30d/90d/1y/custom, capital, slippage bps, Run/Cancel, Run on save.
- Right, top to bottom:
  1. Header: round icon button (run history; pick 2 to compare), strategy name + subtitle
     ("BTC-PERP · 1h · 90d · $10,000"), pill toggle **Overview / Trades**.
  2. Status rows with round badges: ✓ "Ran 2,160 bars to +$860"; ! "Biggest drawdown Mar 3 → Mar 19
     −21.4%"; failure "NameError on line 8" (click jumps to the line); while running: fetching n/total,
     rate-limit wait, progress, Cancel.
  3. Equity card: Start / Peak / Trough / End headers, equity band, drawdowns as red hatched flows,
     % pills, caption "Height = equity", compare adds a dashed second line.
  4. Trades card "Trades N by outcome": dot grid (1 dot = 1 trade), wins / losses / liquidated /
     open, legend with counts, ✦ one computed insight, pills **Show trades** / **Ask why**.
  5. Composer (agent): textarea, + to attach run context, **Ask / Plan** pill, round send, streamed
     thread.
  - Trades tab: Vela candles with entry/exit markers, trades table, full stats grid (null → "—"),
    collapsible strategy log.
  - Footer "Powered by PyneSys (https://pynesys.io)": **required** by PyneCore's licence NOTICE.
- Tokens: `bg-background/surface/panel/panel-2`, `border-line`, `text-pos` #5cc08f, `text-neg`
  #e5534b, `warn` #e0a43a, primary/`up` #4c9be8; `rounded-window/panel/chip/control`; Manrope +
  Geist Mono. Canvas hex copies in `widgets/chart/colors.ts`. Hand-rolled SVG for equity/dot cards
  (pattern: `pages/portfolio/EquityChart.tsx`), Vela only for candles.

### Next steps
1. Review the branch's work (`git show --stat 4db2fad`), sort out `lazy-importer`.
2. Mock-browser check of every state (empty, running, rate-limited, failed with line, done with
   0 / 1 / many trades, long names) at 900 and 1280 px: `cd client && bun run dev --port 1430`
   with the mock data source.
3. Ask the owner, then launch the real app from the branch (fresh build; not while another dev app
   runs: port 1420 and the data dir collide). Test: run the SMA template on 90d BTC, Trades tab,
   break a strategy and click the error line, LSP completion on `ta.`, Cancel mid-run.
4. Remaining UI: run history + compare, Run on save, anything off vs the reference.
5. **Phase 3, the built-in agent (opencode).** Owner's choices: built in, local + free, configurable,
   default model = opencode's free models (Settings can switch to Ollama / LM Studio / own key).
   - Facts: `anomalyco/opencode` v2.4.6, MIT; official binary 118 MB zipped / 237 MB unpacked;
     `@opencode/sdk` `OpenCode.create()` needs Bun/Node + native modules (sqlite, pty, watcher), so
     not in the webview.
   - Plan: own sidecar `client/src-tauri/agent/agent.ts` (pinned `@opencode/sdk`) built with
     `bun build --compile` → `kimia-agent` (Tauri `externalBin`), newline-JSON over stdio with Rust
     (no port, CSP unchanged), `run_backtest` as an in-process tool calling back into Rust.
   - **Step 0 spike first:** measure the compiled size, prove native modules load. Bundle if it adds
     ≤ ~40 MB zipped to the dmg, otherwise download on first use (sha256-pinned, signed): **ask the
     owner with the number, and before any download.** Fallback: official `opencode serve` on
     127.0.0.1 + `OPENCODE_PASSWORD`, Rust proxies `/api/*` + SSE.
   - Isolation: `OPENCODE_CONFIG_DIR=<data>/agent`, `OPENCODE_DB=<data>/agent/opencode.db`,
     `OPENCODE_DISABLE_AUTOUPDATE=1`, `OPENCODE_DISABLE_PROJECT_CONFIG=1`,
     `OPENCODE_DISABLE_CLAUDE_CODE=1`; run under `sandbox-exec` with writes only to the strategies dir
     + `<data>/agent`. The agent must never see wallet files or keys.
   - Config: `default_agent: "strategy"` (PyneCore / kimia_bt prompt + a `python/AGENTS.md` cheat
     sheet); permissions deny `*`, allow read/glob/grep/edit, deny external_directory, shell,
     webfetch, websearch, subagent; built-in plan/build agents off.
   - Ask = edits denied (answers only). Plan = edits allowed → session diff shown in the editor →
     Accept, or Reject = revert.
   - Signing: hardened runtime + `allow-jit` + `allow-unsigned-executable-memory`; prove in a
     release build (`codesign --verify --deep --strict`). Add opencode MIT + ripgrep notices to
     `NOTICE`.
6. Open questions for the owner: Ask / Plan labels OK? Agent bundled vs downloaded (after the
   spike)?
7. When done: ask the owner, then PR `feat/backtest-ui` → `main` (merge `main` in only at that
   point and resolve conflicts as described in section 1).
