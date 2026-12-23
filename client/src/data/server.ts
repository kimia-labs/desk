import type { StreamEvent, Sub, Venue } from "@/model";
import { noteAge } from "@/lib/oldData";
import { isErrorDto, toErrorDto, type CgStatus, type DataSource } from "./source";

// Market data from desk-server (main/server); wallet, account, orders and algos stay on the
// local Rust source, which signs and sends orders to venues directly. The server WS reconnects
// with backoff and re-sends the full sub set; the server replays snapshots on subscribe.
// Jupiter Predict data is Polymarket's and is fetched on the device only: every read and
// stream sub for it goes to local Rust, never to the server.

// Hyperliquid too: its data is public and the server has no feed for it.
const ON_DEVICE: string[] = ["jupiter_predict", "hyperliquid"] satisfies Venue[];
const onDevice = (venue: string) => ON_DEVICE.includes(venue);
const subOnDevice = (s: Sub) => "venue" in s && onDevice(s.venue);

/** Spot tokens and launches exist on the server only. */
const servedByRust = (s: Sub) => "venue" in s && s.venue !== "solana";

/** A server that doesn't answer in this time counts as unreachable. */
const TIMEOUT_MS = 10_000;
const BACKOFF_MIN_MS = 1_000;
const BACKOFF_MAX_MS = 30_000;
/** WebSocket.OPEN */
const OPEN = 1;
/** The server answers /v1/cg only with it: a custom header forces a CORS preflight. */
const CG_HEADERS = { "x-desk-client": "desk" };

type Socket = Pick<WebSocket, "send" | "close" | "readyState"> & {
  onopen: (() => void) | null;
  onmessage: ((m: { data: unknown }) => void) | null;
  onclose: (() => void) | null;
};

export interface ServerDeps {
  /** Rust source: everything but market data. */
  local: DataSource;
  openSocket?: (url: string) => Socket;
  fetch?: typeof fetch;
  /** Server stream lost (true) or back (false): Pacifica and Phoenix come from local Rust meanwhile. */
  onDown?: (down: boolean) => void;
}

export function serverSource(baseUrl: string, deps: ServerDeps): DataSource {
  const { local } = deps;
  const base = baseUrl.replace(/\/+$/, "");
  const openSocket = deps.openSocket ?? ((url) => new WebSocket(url) as unknown as Socket);
  const fetchFn = deps.fetch ?? fetch;

  type Params = Record<string, string | number | string[] | undefined>;
  const get = async <T>(path: string, params: Params = {}, init?: RequestInit): Promise<T> => {
    const query = new URLSearchParams(
      Object.entries(params).flatMap(([k, v]) => (v === undefined ? [] : [[k, String(v)]])),
    );
    const unreachable = (e: unknown) => {
      throw { kind: "network", message: `Data server unreachable (${base}): ${toErrorDto(e).message}` };
    };
    const res = await fetchFn(`${base}${path}?${query}`, { ...init, signal: AbortSignal.timeout(TIMEOUT_MS) }).catch(unreachable);
    const text = await res.text().catch(unreachable);
    let body: unknown;
    try {
      body = JSON.parse(text);
    } catch {
      body = undefined;
    }
    // the server sends ErrorDto; a proxy in front (ALB, WAF) may send plain text or HTML
    if (!res.ok && res.status >= 502 && res.status <= 504 && !isErrorDto(body)) unreachable(new Error(`HTTP ${res.status}`));
    if (!res.ok) throw toErrorDto(body ?? new Error(`HTTP ${res.status}: ${text.slice(0, 200)}`));
    if (path.startsWith("/v1/cg/")) noteAge(path, body, res.headers);
    return body as T;
  };

  /** Server stream lost: venue data comes from local Rust until it is back. */
  let down = false;
  /** A venue read the server can't be reached for is answered by local Rust. */
  const orLocal = async <T>(venue: string, local: () => Promise<T>, remote: () => Promise<T>): Promise<T> => {
    if (down || onDevice(venue)) return local();
    return remote().catch((e: unknown) => {
      if (toErrorDto(e).kind === "network") return local();
      throw e;
    });
  };

  const cg = <T>(path: string, params?: Params) => get<T>(`/v1/cg/${path}`, params, { headers: CG_HEADERS });
  const seg = encodeURIComponent;

  let subs: Sub[] = [];
  let socket: Socket | null = null;
  /** Reconnect the open stream now, skipping any backoff wait. */
  let reconnectNow = () => {};
  /** Rust streams the on-device venues always, the rest only while the server is down. */
  const setLocalSubs = () => local.setSubs(down ? subs.filter(servedByRust) : subs.filter(subOnDevice));
  const sendSubs = () =>
    socket?.readyState === OPEN &&
    socket.send(JSON.stringify({ op: "set", subs: subs.filter((s) => !subOnDevice(s)) }));

  return {
    ...local,
    kind: "server",

    markets: (venue) => orLocal(venue, () => local.markets(venue), () => get("/v1/markets", { venue })),
    tickers: (venue) => orLocal(venue, () => local.tickers(venue), () => get("/v1/tickers", { venue })),
    events: () => local.events(),
    book: (venue, symbol) => orLocal(venue, () => local.book(venue, symbol), () => get("/v1/book", { venue, symbol })),
    candles: (venue, symbol, interval, from, to) =>
      orLocal(venue, () => local.candles(venue, symbol, interval, from, to), () => get("/v1/candles", { venue, symbol, interval, from, to })),
    fundingHistory: (venue, symbol, from, to) =>
      orLocal(venue, () => local.fundingHistory(venue, symbol, from, to), () => get("/v1/funding", { venue, symbol, from, to })),

    cgStatus: async () => (await get<{ coingecko?: CgStatus }>("/health")).coingecko ?? { status: "off" },
    spotSearch: (q) => cg("search", { q }),
    coin: (id) => cg(`coins/${seg(id)}`),
    tokenOverview: (mint) => cg(`tokens/${seg(mint)}`),
    tokenPools: (mint) => cg(`tokens/${seg(mint)}/pools`),
    pool: (address) => cg(`pools/${seg(address)}`),
    pools: (addresses) => cg("pools", { addresses }),
    poolFilter: ({ dexes, sort, fdvMin, page }) => cg("pools/filter", { dexes, sort, fdv_min: fdvMin, page }),
    trendingPools: () => cg("pools/trending"),
    poolCandles: (pool, interval, from, to) => cg(`pools/${seg(pool)}/ohlcv`, { interval, from, to }),
    poolTrades: (pool, minUsd) => cg(`pools/${seg(pool)}/trades`, { min_usd: minUsd }),
    tokenSafety: (mint) => cg(`tokens/${seg(mint)}/safety`),
    tokenHolders: (mint) => cg(`tokens/${seg(mint)}/holders`),
    topTraders: (mint) => cg(`tokens/${seg(mint)}/traders`),
    walletHoldings: (address) => cg(`wallets/${seg(address)}/holdings`),
    walletPnl: (address) => cg(`wallets/${seg(address)}/pnl`),
    walletTrades: (address, cursor) => cg(`wallets/${seg(address)}/trades`, { cursor }),
    launches: () => cg("launches"),
    launchScores: (mints) => cg("launches/scores", { mints }),
    graduating: (fdvMin) => cg("graduating", { fdv_min: fdvMin }),
    derivatives: () => cg("derivatives"),
    derivHistory: (exchange, symbol, from, to) => cg("derivatives/history", { exchange, symbol, from, to }),
    rwa: () => cg("rwa"),
    sectors: () => cg("sectors"),
    cgNews: () => cg("news"),
    insights: () => cg("insights"),
    cohort: (from, to, dexes) => cg("cohort", { from, to, dexes }),

    openStream(onEvent) {
      let closed = false;
      let delay = BACKOFF_MIN_MS;
      let retry: ReturnType<typeof setTimeout> | undefined;
      const served = new Set<Venue>();
      const localStatus = new Map<Venue, StreamEvent>();
      const setDown = (next: boolean) => {
        if (down === next) return;
        down = next;
        setLocalSubs();
        deps.onDown?.(down);
      };

      // Rust keeps desk/account/algo and the on-device venue's feed. Other venues' Rust status
      // describes only the account link (the desk event carries it); their feed status comes
      // from the server, unless that is down.
      const closeLocal = local.openStream((e) => {
        if (e.type === "status") {
          localStatus.set(e.data.venue, e);
          if (!down && !onDevice(e.data.venue)) return;
        }
        onEvent(e);
      });
      setLocalSubs();

      const connect = () => {
        const ws = openSocket(`${base.replace(/^http/, "ws")}/v1/stream`);
        socket = ws;
        const slow = setTimeout(() => ws.close(), TIMEOUT_MS);
        ws.onopen = () => {
          clearTimeout(slow);
          delay = BACKOFF_MIN_MS;
          setDown(false);
          sendSubs();
        };
        ws.onmessage = (m) => {
          if (typeof m.data !== "string") return;
          for (const e of JSON.parse(m.data) as StreamEvent[]) {
            if (e.type === "status") served.add(e.data.venue);
            onEvent(e);
          }
        };
        ws.onclose = () => {
          clearTimeout(slow);
          if (closed || socket !== ws) return;
          // local ticks bring these feeds back at once when Rust has the venue
          served.forEach((venue) => onEvent(localStatus.get(venue) ?? { type: "status", data: { venue, status: "disconnected" } }));
          setDown(true);
          retry = setTimeout(connect, delay);
          delay = Math.min(delay * 2, BACKOFF_MAX_MS);
        };
      };
      connect();
      reconnectNow = () => {
        clearTimeout(retry);
        delay = BACKOFF_MIN_MS;
        const old = socket;
        socket = null; // its onclose must not schedule a second connect
        old?.close();
        connect();
      };

      return () => {
        closed = true;
        reconnectNow = () => {};
        clearTimeout(retry);
        socket?.close();
        socket = null;
        closeLocal();
      };
    },

    setSubs(next) {
      subs = next;
      setLocalSubs();
      sendSubs();
    },

    /** Feed Retry: reconnect the server stream now (and the local venue link for the account). */
    async reconnect(venue) {
      if (!onDevice(venue)) reconnectNow();
      await local.reconnect(venue);
    },
  };
}
