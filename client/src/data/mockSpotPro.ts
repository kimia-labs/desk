import type { CopyConfig, CopyEntry, CopyFollow, CopyState, SpotOrder, SpotOrderRequest } from "@/gen";
import { overview } from "./mockCg/tokens";
import type { SpotProSource } from "./spotPro";

let tip: number | null = null;
let rpc: string | null = null;
let orders: SpotOrder[] = [];
let copy: CopyState = { follows: [], log: [] };

const setFollows = (f: (all: CopyFollow[]) => CopyFollow[]) => (copy = { ...copy, follows: f(copy.follows) });

/** One trade copied and one skipped, the first time a follow is switched on. */
function sampleTrades({ id, config: c }: CopyFollow) {
  if (copy.log.some((e) => e.followId === id)) return;
  const usd = Math.min(c.size.type === "fixed" ? c.size.value : 25, c.maxTradeUsd);
  const isSpot = c.source === "solana";
  const base = { followId: id, at: Date.now(), symbol: "", opens: true, long: true, orderId: null };
  const log: CopyEntry[] = [
    { ...base, id: crypto.randomUUID(), what: isSpot ? "Buy WIF" : "Open SOL long", usd, status: "copied", note: null },
    { ...base, id: crypto.randomUUID(), at: Date.now() - 60_000, what: isSpot ? "Buy 7xKX…gAsU" : "Open BTC short", usd: null, status: "skipped", note: `the price is +3.4% from theirs, over your ${c.maxDriftPct}%` },
  ];
  copy = { log: [...log, ...copy.log], follows: copy.follows.map((f) => (f.id === id ? { ...f, spentTodayUsd: usd, openUsd: usd } : f)) };
}

const refuse = (code: string, message: string) => ({ kind: "rejected", code, message });

/** Like Rust: buys and stops act at or under their price, sells at or over it. */
export const isPastPrice = ({ kind, price }: Pick<SpotOrderRequest, "kind" | "price">, px: number) => (kind === "sell_above" ? px >= price : px <= price);

const endOrder = (id: string) => (orders = orders.map((o) => (o.id === id ? { ...o, status: "cancelled", updatedAt: Date.now() } : o)));

/** Panic: copy trading goes off and spot orders but stop-losses end. */
export function stopMockSpotPro() {
  orders.filter((o) => o.status === "waiting" && o.kind !== "stop_loss").forEach((o) => endOrder(o.id));
  setFollows((all) => all.map((f) => ({ ...f, on: false })));
}

export const mockSpotPro: Omit<SpotProSource, "telegramCommandsSet"> = {
  spotProtection: async () => tip,
  async spotProtectionSet(next) {
    if (next !== null && !(next >= 1_000 && next <= 50_000_000)) throw refuse("tip_invalid", "the tip must be 1000 to 50000000 lamports");
    tip = next;
  },
  spotOrders: async () => orders,
  async spotOrderPlace(req) {
    if (!(req.price > 0 && Number(req.amount) > 0)) throw refuse("spot_order", "give a price and an amount above 0");
    const px = overview(req.mint).priceUsd;
    if (isPastPrice(req, px)) throw refuse("spot_order", `${req.ticker} is at $${px} now, already past your price. Trade it at market instead`);
    const now = Date.now();
    const order: SpotOrder = { ...req, id: crypto.randomUUID(), status: "waiting", note: null, quoteId: null, filledSize: null, avgPrice: null, createdAt: now, updatedAt: now, fails: 0 };
    orders = [order, ...orders];
    return order;
  },
  async spotOrderCancel(id) {
    if (orders.find((o) => o.id === id)?.status !== "waiting") throw refuse("spot_order", "that order is not waiting any more");
    endOrder(id);
  },
  copyList: async () => copy,
  async copyAdd(config: CopyConfig) {
    if (copy.follows.some((f) => f.config.address === config.address)) throw refuse("copy", "you follow that wallet already");
    setFollows((all) => [...all, { id: crypto.randomUUID(), config, on: false, spentTodayUsd: 0, openUsd: 0, problem: null }]);
    return copy;
  },
  async copyUpdate(id, config) {
    setFollows((all) => all.map((f) => (f.id === id ? { ...f, config } : f)));
    return copy;
  },
  async copySetOn(id, on) {
    setFollows((all) => all.map((f) => (f.id === id ? { ...f, on } : f)));
    if (on) copy.follows.filter((f) => f.id === id).forEach(sampleTrades);
    return copy;
  },
  async copyRemove(id) {
    copy = { follows: copy.follows.filter((f) => f.id !== id), log: copy.log.filter((e) => e.followId !== id) };
    return copy;
  },
  rpcGet: async () => ({ address: rpc }),
  async rpcSet(raw) {
    const url = URL.canParse(raw.trim()) ? new URL(raw.trim()) : null;
    const isLocal = url !== null && ["localhost", "127.0.0.1"].includes(url.hostname);
    if (!url || !(url.protocol === "https:" || (url.protocol === "http:" && isLocal))) throw refuse("rpc_address", "the address must start with https:// (http only for localhost)");
    await new Promise((r) => setTimeout(r, 300));
    if (url.hostname.includes("devnet")) throw refuse("rpc_address", "it is not Solana mainnet, but devnet, testnet or a local chain");
    rpc = `${url.host}${url.pathname !== "/" || url.search ? "/••••" : ""}`;
    return { address: rpc };
  },
  async rpcReset() {
    rpc = null;
    return { address: null };
  },
};
