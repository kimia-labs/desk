# desk-server

Central Desk backend, phase P0: shared market data. Plan: `tasks/backend-plan.md`.

One upstream connection per venue (Pacifica, Phoenix), shared by every client. Jupiter
Predict is not served here: its data is Polymarket's, fetched on the user's device only. Clients subscribe over one WebSocket; REST reads are cached so all users share the
server's venue rate limits gracefully; candles are stored in Postgres.
**Non-custodial:** no keys, no signing, no orders. Clients sign and send orders to venues.

```
venues ──Venue::run──▶ ingest ──▶ hub (topics, ref counts, snapshots) ──broadcast──▶ ws sessions
                         └──▶ history (Postgres candles) ◀── REST /v1/candles
```

## Layout

| Path | What |
|---|---|
| `src/main.rs` | boot: env config, logs, DB, listen, graceful shutdown (SIGTERM) |
| `src/config.rs` | env vars (see `.env.example`) |
| `src/venues.rs` | venue clients from the shared `crates/*` |
| `src/ingest.rs` | supervised venue streams (`desk_engine::run_venue`) → hub + history |
| `src/hub/` | in-process pub/sub: topics, ref-counted upstream subscriptions, snapshots, merged books |
| `src/gateway/` | axum: `ws.rs` stream sessions, `rest.rs` reads, `protocol.rs` client messages, `ip.rs` per-address cap, `error.rs` |
| `src/history/` | candle buffer → Postgres upserts every 5 s; read-through with venue backfill |
| `src/cache.rs` | TTL single-flight cache for upstream REST |
| `migrations/` | SQL migrations (run at startup) |
| `tests/stream.rs` | end-to-end: real server, fake venue, WebSocket + HTTP clients |

Wire types (`Sub`, `StreamEvent`, `ErrorDto`, batch coalescer) live in `crates/wire`, shared
with the desktop app, so app and server can't drift.

## Run

```sh
# from main/
cargo run -p desk-server                          # no DB: candles go straight to venues
cd server && cp .env.example .env && docker compose up --build   # server + Postgres
```

The server reads `server/.env` (or `.env` when run from `server/`) at start; variables already
set in the environment win. It binds `127.0.0.1:8080` unless `BIND_ADDR` says otherwise.

## CoinGecko

Set `CG_API_KEY` (Pro key) in `server/.env` to turn on the Solana spot data. Unset = off. The
key stays on the server: it never appears in logs, `Debug` output, URLs or responses. Other
`CG_*` settings (base URLs, rpm, daily credit cap, funding exchanges) are listed in
`.env.example`. Binding a public address with the key set and no `TRUST_PROXY` logs a warning,
since anyone reaching the port spends the key's credits.

## API

| | |
|---|---|
| `GET /health` | `{"status":"ok","db":"ok\|down\|off","venues":{...}}` |
| `GET /v1/markets?venue=` | cached 60 s |
| `GET /v1/tickers?venue=` | cached 2 s |
| `GET /v1/book?venue=&symbol=` | live snapshot if streamed, else cached 1 s |
| `GET /v1/candles?venue=&symbol=&interval=&from=&to=` | unix seconds, ≤ 5000 bars; from Postgres, venue backfill |
| `GET /v1/stream` | WebSocket, below |

Errors: HTTP status + `ErrorDto` body (`{"kind","message","code?","retryAfterMs?"}`), same as the app.

### Stream

- Client → `{"op":"set","subs":[<Sub>...]}`: the **full** desired set (same `Sub` shape as the
  app: `ticker`, `book` with venue or `"merged"`, `candles`, `trades`). ≤ 256 topics.
- Server → JSON arrays of `StreamEvent`, one per 50 ms tick; snapshots coalesce latest-wins.
- On subscribe you get the current snapshot first. Venue `status` events go to everyone.
- A slow client is resynced from snapshots instead of stalling (trades in the gap are skipped).
- Upgrade refused: `429` over `MAX_SESSIONS_PER_IP` (20) from one address, `503` over `MAX_SESSIONS`.
- Close codes: `1008` bad message, `1001` server restarting (reconnect). Server pings every
  20 s; 60 s of silence drops the client.

## Deploy (AWS, Docker)

Image: `docker build -f server/Dockerfile -t desk-server .` from `main/` (distroless, non-root,
JSON logs). Env from Secrets Manager/SSM. Health check: `GET /health`. Behind an ALB: enable
WebSocket idle timeout ≥ 60 s, `TRUST_PROXY=1` (client IP from `X-Forwarded-For`), and per-IP
request rate limits in AWS WAF. Terraform/Ansible: `main/infra/`.

## Limits (ponytail, by design)

- Every session filters the full broadcast: fine to a few thousand sessions; then shard or NATS.
- Candle coverage tolerates 5% missing bars before asking the venue again.
- No accounts/auth yet (P1).
