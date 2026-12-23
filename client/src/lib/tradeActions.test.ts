import { afterAll, beforeAll, describe, expect, spyOn, test } from "bun:test";
import { toast } from "sonner";
import type { OpenOrder, Position } from "@/model";

// tradeActions pulls in the persisted stores, which read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { cancelAllOrders, closeOrder, findTpslRows, isCancellable, limitAtBestOrder, removeTpsl, reverseOrders, tpslLegOf, triggerLabel } = await import("./tradeActions");
// a namespace: `source` is only set by initSource
const data = await import("@/data/source");
const { useAccount } = await import("@/store/account");
const { useSession } = await import("@/store/session");
const { useSensitive } = await import("./sensitive");

const SOL = { lot: 0.01, tick: 0.001, decimals: 3 };
const position = (extra: Partial<Position> = {}): Position => ({
  venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1.37, entry: 150, mark: 151, uPnl: 1.37, margin: 30, equityUsd: 31.37, ...extra,
});

test("closeOrder floors the fraction to the lot, never up", () => {
  expect(closeOrder(position(), 1, SOL)?.size).toEqual({ unit: "base", value: "1.37" });
  // 0.685 → 0.68, 0.3425 → 0.34
  expect(closeOrder(position(), 0.5, SOL)?.size.value).toBe("0.68");
  expect(closeOrder(position(), 0.25, SOL)?.size.value).toBe("0.34");
  // float slack: 0.3 of 1 lot-0.1 position is exactly 3 lots
  expect(closeOrder(position({ size: 1 }), 0.3, { ...SOL, lot: 0.1 })?.size.value).toBe("0.3");
  expect(closeOrder(position({ size: 0.01 }), 0.5, SOL)).toBeNull();
  expect(() => closeOrder(position(), 0, SOL)).toThrow(RangeError);
  expect(() => closeOrder(position(), 1.5, SOL)).toThrow(RangeError);
});

test("closeOrder sides: reduce-only perps, sell held outcome for predictions", () => {
  expect(closeOrder(position(), 1, SOL)).toMatchObject({ side: "sell", reduceOnly: true, kind: { type: "market" } });
  expect(closeOrder(position({ side: "short" }), 1, SOL)).toMatchObject({ side: "buy", reduceOnly: true });
  const yes = position({ venue: "jupiter_predict", kind: "prediction", side: "yes", size: 12.3456789 });
  expect(closeOrder(yes, 1, undefined)).toMatchObject({ side: "sell", outcome: "yes", reduceOnly: false, size: { value: "12.345678" } });
});

test("limitAtBestOrder: reduce-only GTC at the tick", () => {
  expect(limitAtBestOrder(position(), 151.23456, SOL)).toMatchObject({
    side: "sell",
    reduceOnly: true,
    size: { value: "1.37" },
    kind: { type: "limit", price: "151.235", tif: "gtc" },
  });
  expect(limitAtBestOrder(position({ kind: "prediction", side: "yes" }), 0.5, SOL)).toBeNull();
});

test("reverseOrders: full close then same-size opposite open", () => {
  const [close, open] = reverseOrders(position({ side: "short" }), SOL)!;
  expect(close).toMatchObject({ side: "buy", reduceOnly: true, size: { value: "1.37" } });
  expect(open).toMatchObject({ side: "buy", reduceOnly: false, size: { value: "1.37" } });
  expect(open.clientId).not.toBe(close.clientId);
});

const order = (extra: Partial<OpenOrder>): OpenOrder => ({
  venue: "phoenix", symbol: "SOL", side: "sell", size: 1, status: "open", orderType: "limit", venueOrderId: "1", reduceOnly: false, ...extra,
});
const stop = (extra: Partial<OpenOrder> = {}) => order({ orderType: "stop_market", triggerPrice: 140, reduceOnly: true, ...extra });

test("a stop that opens a position is not a stop-loss", () => {
  const entry = stop({ reduceOnly: false });
  expect(tpslLegOf(entry)).toBeNull();
  expect(isCancellable(entry)).toBe(true);
  expect([triggerLabel(entry), triggerLabel(stop()), triggerLabel(order({}))]).toEqual(["Stop", "SL", null]);
  // a long is closed by reduce-only sells only
  const mine = [stop({ venueOrderId: "a" }), stop({ venueOrderId: "b" })];
  const others = [entry, stop({ side: "buy" }), stop({ venue: "pacifica" }), stop({ symbol: "BTC" })];
  expect(findTpslRows([...others, ...mine], position(), "stopLoss")).toEqual(mine);
});

test("tpslLegOf / isCancellable: trigger legs and pending orders survive cancel-all", () => {
  expect(tpslLegOf(order({ orderType: "take_profit_market", triggerPrice: 160, reduceOnly: true }))).toBe("takeProfit");
  expect(tpslLegOf(order({ orderType: "stop_limit", triggerPrice: 140, price: 139, reduceOnly: true }))).toBe("stopLoss");
  expect(tpslLegOf(order({ orderType: "stop_market" }))).toBeNull();
  expect(tpslLegOf(order({}))).toBeNull();
  expect(isCancellable(order({}))).toBe(true);
  expect(isCancellable(order({ status: "pending" }))).toBe(false);
  expect(isCancellable(order({ orderType: "stop_market", triggerPrice: 140, reduceOnly: true }))).toBe(false);
});

describe("against a source", () => {
  let restore: () => void;
  beforeAll(async () => {
    await data.initSource("mock");
    // test files share these modules
    const [source, original, account, session] = [data.source, { ...data.source }, useAccount.getState(), useSession.getState()];
    restore = () => {
      Object.assign(source, original);
      useAccount.setState(account, true);
      useSession.setState(session, true);
    };
  });
  afterAll(() => restore());

  test("removing a stop asks for approval, spares stop entries and cancels a shared id once", async () => {
    const rows = [stop({ reduceOnly: false, venueOrderId: "entry" }), stop({ venueOrderId: "leg" }), stop({ venueOrderId: "leg" }), stop({ venueOrderId: "own" })];
    useAccount.setState({
      wallet: { ...useAccount.getState().wallet, kind: "key", touchId: false, storage: "file" },
      desk: { totalEquityUsd: 0, uPnl: 0, venues: [{ venue: "phoenix", status: "ok", equityUsd: 0, uPnl: 0, positions: [position()], openOrders: rows }] },
    });
    useSession.setState({ mode: { mode: "every_trade" } });
    const cancelled: string[] = [];
    data.source.confirmSensitive = async () => {};
    data.source.cancelOrder = async (_venue, _symbol, id) => void cancelled.push(id);
    let isApproving = false;
    let asked = 0;
    const off = useSensitive.subscribe(({ request }, before) => {
      if (!request || request.id === before.request?.id) return;
      asked++;
      if (isApproving) void request.run("pw").then(() => request.finish(true));
      else request.finish(false);
    });
    await removeTpsl(position(), "stopLoss");
    expect([asked, cancelled]).toEqual([1, []]);
    isApproving = true;
    await removeTpsl(position(), "stopLoss");
    off();
    expect(cancelled).toEqual(["leg", "own"]);
  });

  test("a refused cancel-all never shows a green count", async () => {
    const success = spyOn(toast, "success");
    const error = spyOn(toast, "error");
    useAccount.setState({ wallet: { ...useAccount.getState().wallet, kind: "watch_only" } });
    data.source.cancelAll = async () => {
      throw { kind: "rejected", message: "cancelled 1 of 2 orders: refused" };
    };
    expect(await cancelAllOrders(["hyperliquid"])).toBe(0);
    expect(success).not.toHaveBeenCalled();
    expect(error).toHaveBeenCalledTimes(1);
    success.mockRestore();
    error.mockRestore();
  });
});
