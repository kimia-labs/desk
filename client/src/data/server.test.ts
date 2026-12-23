import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import type { StreamEvent, Sub } from "@/model";
import { isOld, oldNotice, useOld } from "@/lib/oldData";
import { serverSource } from "./server";
import type { DataSource } from "./source";

class FakeSocket {
  readyState = 0;
  sent: unknown[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((m: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(public url: string) {}
  send(s: string) {
    this.sent.push(JSON.parse(s));
  }
  close() {
    this.readyState = 3;
    this.onclose?.();
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  push(events: StreamEvent[]) {
    this.onmessage?.({ data: JSON.stringify(events) });
  }
}

const SOL: Sub = { type: "ticker", venue: "phoenix", symbol: "SOL" };
const status = (venue: string, s: string) => ({ type: "status", data: { venue, status: s } }) as StreamEvent;

function rig() {
  const sockets: FakeSocket[] = [];
  const down: boolean[] = [];
  const localEvents: Array<(e: StreamEvent) => void> = [];
  const local = {
    kind: "rust",
    openStream: (on: (e: StreamEvent) => void) => (localEvents.push(on), () => {}),
    setSubs: jest.fn(),
    reconnect: jest.fn(async () => {}),
    walletStatus: async () => ({ kind: "none" }),
    markets: jest.fn(async () => ["local"]),
    tickers: jest.fn(async () => ["local"]),
    events: jest.fn(async () => ["local"]),
    book: jest.fn(async () => "local"),
    candles: jest.fn(async () => ["local"]),
  } as unknown as DataSource;
  const fetchFn = jest.fn(async (url: string) =>
    url.includes("venue=nope")
      ? new Response(JSON.stringify({ kind: "rejected", message: "venue nope not served" }), { status: 400 })
      : new Response("[1]"),
  );
  const src = serverSource("http://srv:8080/", {
    local,
    openSocket: (url) => (sockets.push(new FakeSocket(url)), sockets.at(-1)!),
    fetch: fetchFn as unknown as typeof fetch,
    onDown: (d) => down.push(d),
  });
  const got: StreamEvent[] = [];
  const close = src.openStream((e) => got.push(e));
  return { src, local, down, sockets, localEvents, fetchFn, got, close };
}

beforeEach(() => jest.useFakeTimers());
afterEach(() => jest.useRealTimers());

test("market subs go to the server, never to rust; rust keeps the wallet", async () => {
  const r = rig();
  expect(r.sockets[0].url).toBe("ws://srv:8080/v1/stream");
  r.src.setSubs([SOL]); // before open: sent on open
  r.sockets[0].open();
  expect(r.sockets[0].sent).toEqual([{ op: "set", subs: [SOL] }]);
  expect(r.local.setSubs).toHaveBeenCalledWith([]);
  expect(r.local.setSubs).not.toHaveBeenCalledWith([SOL]);
  expect((await r.src.walletStatus()).kind).toBe("none");
});

test("server events pass through; rust status is dropped, rust desk kept", () => {
  const r = rig();
  r.sockets[0].open();
  const tick = { type: "ticker", data: { marketId: "phoenix:SOL", last: 1 } } as unknown as StreamEvent;
  r.sockets[0].push([status("phoenix", "ok"), tick]);
  r.localEvents[0](status("phoenix", "disconnected"));
  r.localEvents[0]({ type: "desk", data: {} } as StreamEvent);
  expect(r.got.map((e) => e.type)).toEqual(["status", "ticker", "desk"]);
});

test("a dropped stream marks served venues disconnected and resubscribes after backoff", () => {
  const r = rig();
  r.src.setSubs([SOL]);
  r.sockets[0].open();
  r.sockets[0].push([status("phoenix", "ok")]);
  r.sockets[0].close();
  expect(r.got.at(-1)).toEqual(status("phoenix", "disconnected"));
  jest.advanceTimersByTime(999);
  expect(r.sockets).toHaveLength(1);
  jest.advanceTimersByTime(1);
  expect(r.sockets).toHaveLength(2);
  r.sockets[1].open();
  expect(r.sockets[1].sent).toEqual([{ op: "set", subs: [SOL] }]);
});

test("Retry reconnects at once; closing stops reconnecting", async () => {
  const r = rig();
  r.sockets[0].open();
  await r.src.reconnect("phoenix");
  expect(r.sockets).toHaveLength(2);
  expect(r.local.reconnect).toHaveBeenCalledWith("phoenix");
  r.close();
  jest.advanceTimersByTime(60_000);
  expect(r.sockets).toHaveLength(2);
});

test("REST reads hit /v1 and server errors arrive as ErrorDto", async () => {
  const r = rig();
  expect(await r.src.markets("phoenix")).toEqual([1]);
  expect(r.fetchFn.mock.calls[0][0]).toBe("http://srv:8080/v1/markets?venue=phoenix");
  await r.src.candles("phoenix", "SOL", "1m", 10, 20);
  expect(r.fetchFn.mock.calls[1][0]).toBe(
    "http://srv:8080/v1/candles?venue=phoenix&symbol=SOL&interval=1m&from=10&to=20",
  );
  await expect(r.src.markets("nope" as never)).rejects.toEqual({
    kind: "rejected",
    message: "venue nope not served",
  });
});

const JUP: Sub = { type: "book", venue: "jupiter_predict", symbol: "POLY-1" };

test("jupiter_predict (Polymarket data) never touches the server: reads and subs stay on device", async () => {
  const r = rig();
  r.sockets[0].open();
  r.src.setSubs([SOL, JUP]);
  expect(r.sockets[0].sent.at(-1)).toEqual({ op: "set", subs: [SOL] });
  expect(r.local.setSubs).toHaveBeenLastCalledWith([JUP]);

  expect(await r.src.markets("jupiter_predict")).toEqual(["local"] as never);
  expect(await r.src.tickers("jupiter_predict")).toEqual(["local"] as never);
  expect(await r.src.events()).toEqual(["local"] as never);
  expect(await r.src.book("jupiter_predict", "POLY-1")).toBe("local" as never);
  expect(await r.src.candles("jupiter_predict", "POLY-1", "1h", 1, 2)).toEqual(["local"] as never);
  expect(r.fetchFn).not.toHaveBeenCalled();
});

test("hyperliquid is read on the device, funding history included", async () => {
  const r = rig();
  const local = r.local as unknown as Record<string, unknown>;
  local.fundingHistory = async () => ["local"];
  expect(await r.src.markets("hyperliquid")).toEqual(["local"] as never);
  expect(await r.src.fundingHistory("hyperliquid", "SOL", 1, 2)).toEqual(["local"] as never);
});

test("on-device venue status passes through from rust; Retry for it skips the server socket", async () => {
  const r = rig();
  r.sockets[0].open();
  r.localEvents[0](status("jupiter_predict", "stale"));
  r.localEvents[0](status("phoenix", "disconnected"));
  expect(r.got).toEqual([status("jupiter_predict", "stale")]);
  await r.src.reconnect("jupiter_predict");
  expect(r.sockets).toHaveLength(1);
  expect(r.local.reconnect).toHaveBeenCalledWith("jupiter_predict");
});

test("launches sub is forwarded to the server, never to local", () => {
  const r = rig();
  r.sockets[0].open();
  const launches: Sub = { type: "launches" };
  r.src.setSubs([launches, JUP]);
  expect(r.sockets[0].sent.at(-1)).toEqual({ op: "set", subs: [launches] });
  expect(r.local.setSubs).toHaveBeenLastCalledWith([JUP]);
});

test("CoinGecko reads go to /v1/cg with the client header; /health gives cgStatus", async () => {
  const r = rig();
  await r.src.tokenOverview("Mint1");
  await r.src.poolFilter({ dexes: ["pump-fun", "moonshot"], fdvMin: 30_000 });
  const [[overview, init], [filter]] = r.fetchFn.mock.calls as unknown as [string, RequestInit][];
  expect(overview).toBe("http://srv:8080/v1/cg/tokens/Mint1?");
  expect(init.headers).toEqual({ "x-desk-client": "desk" });
  expect(filter).toBe("http://srv:8080/v1/cg/pools/filter?dexes=pump-fun%2Cmoonshot&fdv_min=30000");

  r.fetchFn.mockImplementation(async () => new Response(JSON.stringify({ status: "ok" })));
  expect(await r.src.cgStatus()).toEqual({ status: "off" });
  const cg = { status: "exhausted", spentToday: 9, budgetToday: 9 };
  r.fetchFn.mockImplementation(async () => new Response(JSON.stringify({ status: "ok", coingecko: cg })));
  expect(await r.src.cgStatus()).toEqual(cg);
});

test("server lost: Pacifica and Phoenix come from rust until it is back, spot and launches wait", async () => {
  const r = rig();
  const BONK: Sub = { type: "ticker", venue: "solana", symbol: "Bonk" };
  r.src.setSubs([SOL, BONK, { type: "launches" }]);
  r.sockets[0].open();
  r.sockets[0].push([status("phoenix", "ok")]);
  r.localEvents[0](status("phoenix", "ok")); // rust's own link, hidden while the server serves
  expect(r.got).toHaveLength(1);

  r.sockets[0].close();
  expect(r.down).toEqual([true]);
  expect(r.local.setSubs).toHaveBeenLastCalledWith([SOL]);
  expect(r.got.at(-1)).toEqual(status("phoenix", "ok"));
  r.localEvents[0](status("phoenix", "stale"));
  expect(r.got.at(-1)).toEqual(status("phoenix", "stale"));
  expect(await r.src.candles("phoenix", "SOL", "1m", 1, 2)).toEqual(["local"] as never);
  expect(r.fetchFn).not.toHaveBeenCalled();

  jest.advanceTimersByTime(1_000);
  r.sockets[1].open();
  expect(r.down).toEqual([true, false]);
  expect(r.local.setSubs).toHaveBeenLastCalledWith([]);
  expect(await r.src.markets("phoenix")).toEqual([1] as never);
});

test("a server that never answers counts as lost", () => {
  const r = rig();
  jest.advanceTimersByTime(10_000);
  expect(r.down).toEqual([true]);
});

test("a read the server can't be reached for is answered by rust; a refusal is not", async () => {
  const r = rig();
  r.fetchFn.mockImplementation(async () => {
    throw new TypeError("Failed to fetch");
  });
  expect(await r.src.markets("phoenix")).toEqual(["local"] as never);
  await expect(r.src.tokenOverview("Mint1")).rejects.toMatchObject({ kind: "network" });
  r.fetchFn.mockImplementation(async () => new Response("<html>bad gateway", { status: 502 }));
  expect(await r.src.markets("pacifica")).toEqual(["local"] as never);
  r.fetchFn.mockImplementation(async () => new Response(JSON.stringify({ kind: "rejected", message: "no" }), { status: 400 }));
  await expect(r.src.markets("phoenix")).rejects.toMatchObject({ kind: "rejected" });
});

test("old CoinGecko answers are marked until a new one comes", async () => {
  const r = rig();
  r.fetchFn.mockImplementation(async () => new Response("{}", { headers: { "x-desk-old": "7200", "retry-after": "3600" } }));
  const old = await r.src.tokenSafety("Mint1");
  expect(isOld(old)).toBe(true);
  expect(oldNotice(useOld.getState())).toStartWith("Some data is old. New data ");
  r.fetchFn.mockImplementation(async () => new Response("{}"));
  expect(isOld(await r.src.tokenSafety("Mint1"))).toBe(false);
  expect(oldNotice(useOld.getState())).toBeNull();
});
