import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import type { OrderRequest, Position } from "@/model";

const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const data = await import("@/data/source");
const { useJournal } = await import("@/store/journal");
const { useSession } = await import("@/store/session");
const { marketSlippageBps, useSettings } = await import("@/store/settings");
const { asksFirst, closeAllPositions, closeOrder, closePosition } = await import("./tradeActions");
const { toRequest } = await import("@/widgets/dom/actions");

const position: Position = { venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 2, entry: 1, mark: 1, uPnl: 0, margin: 1, equityUsd: 1 };
const capOf = (o: OrderRequest | null) => (o?.kind.type === "market" ? o.kind.slippageBps : null);

let restore: () => void;
let sent: OrderRequest[] = [];
beforeAll(async () => {
  await data.initSource("mock");
  const [source, original] = [data.source, { ...data.source }];
  const [settings, session, journal] = [useSettings.getState(), useSession.getState(), useJournal.getState()];
  restore = () => {
    Object.assign(source, original);
    useSettings.setState(settings, true);
    useSession.setState(session, true);
    useJournal.setState(journal, true);
  };
  useSession.setState({ mode: { mode: "session", minutes: null }, isUnlocked: true });
});
afterAll(() => restore());
beforeEach(() => {
  sent = [];
  data.source.placeOrder = async (_venue, req) => {
    sent.push(req);
    return { clientId: req.clientId, venueOrderId: "1", status: "filled", filledSize: 2, avgPrice: 1, txSignature: null, message: null, latencyMs: 1 };
  };
});

test("one setting caps market orders everywhere, held to its range", () => {
  useSettings.setState({ maxSlippageBps: 120 });
  expect(capOf(closeOrder(position))).toBe(120);
  expect(capOf(toRequest({ side: "buy", size: 1, post: false, reduce: false }, { symbol: "SOL", tick: 0.01, decimals: 2 } as never))).toBe(120);
  for (const [saved, used] of [[1, 5], [9_999, 500], [Number.NaN, 50]]) {
    useSettings.setState({ maxSlippageBps: saved });
    expect(marketSlippageBps()).toBe(used);
  }
});

test("Panic keeps enough slippage to fill, however tight the setting", async () => {
  useSettings.setState({ maxSlippageBps: 5 });
  await closeAllPositions([position]);
  useSettings.setState({ maxSlippageBps: 450 });
  await closeAllPositions([position]);
  expect(sent.map(capOf)).toEqual([300, 450]);
});

test("closes stop asking when that is turned off, but ask again after one that wasn't confirmed", async () => {
  useSettings.setState({ confirmActions: true });
  expect(asksFirst(position)).toBe(true);
  useSettings.setState({ confirmActions: false });
  expect(asksFirst(position)).toBe(false);
  data.source.placeOrder = () => Promise.reject({ kind: "unknown", message: "timeout" });
  await closePosition(position);
  expect(asksFirst(position)).toBe(true);
  expect(asksFirst({ ...position, symbol: "ETH" })).toBe(false);
});

test("a second press while a close is on its way sends nothing", async () => {
  const btc = { ...position, symbol: "BTC" };
  await Promise.all([closePosition(btc, 0.5), closePosition(btc, 0.5)]);
  expect(sent).toHaveLength(1);
});
