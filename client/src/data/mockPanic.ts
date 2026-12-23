import type { PanicAsk, PanicReport } from "@/gen";
import { isCancellable } from "@/lib/tradeActions";
import { VENUE_LABEL, type OrderRequest, type Position } from "@/model";
import { toErrorDto, type DataSource } from "./source";

type Api = Pick<DataSource, "panic" | "panicAnswer" | "onPanicAsk" | "panicSlippageSet">;

const VENUES = ["pacifica", "phoenix", "hyperliquid", "jupiter_predict"] as const;
const nameOf = (p: Position) => `${p.size} ${p.symbol} ${p.side} on ${VENUE_LABEL[p.venue]}`;

function closing(p: Position): OrderRequest {
  const isPrediction = p.kind === "prediction";
  return {
    clientId: crypto.randomUUID(),
    symbol: p.symbol,
    side: isPrediction || p.side === "long" ? "sell" : "buy",
    outcome: isPrediction ? p.side : undefined,
    kind: { type: "market", slippageBps: 300 },
    size: { unit: "base", value: String(p.size) },
    reduceOnly: !isPrediction,
  };
}

/** shortcut: one try per order and one approval for all; src-tauri/src/exits.rs has the real rules. */
export function mockPanic(source: () => DataSource, stop: { byItself: () => Promise<unknown>; algos: () => void }, tell: (text: string) => void): Api {
  const askers = new Set<(ask: PanicAsk) => void>();
  let answer: ((ok: boolean) => void) | undefined;

  const mayGo = async (reason: string) => {
    if ((await source().sessionStatus()).unlocked) return true;
    return new Promise<boolean>((resolve) => {
      answer = resolve;
      askers.forEach((ask) => ask({ id: crypto.randomUUID(), reason, orders: null }));
    });
  };

  return {
    async panic(kind) {
      const report: PanicReport = { done: [], left: [], refused: false };
      const attempt = async (what: string, run: () => Promise<unknown>) => {
        try {
          await run();
          report.done.push(what);
        } catch (e) {
          report.left.push(`${what}: ${toErrorDto(e).message}`);
        }
      };
      await stop.byItself();
      const isAllowed = await mayGo("Panic");
      stop.algos();
      if (!isAllowed) return { ...report, left: ["Desk is locked, nothing was sent"], refused: true };
      await Promise.all(
        VENUES.map(async (venue) => {
          const { openOrders, twaps = [], positions } = await source().account(venue);
          if (kind === "close") for (const t of twaps) await attempt(`TWAP ${t.symbol} cancelled`, () => source().venueTwapCancel(venue, t.symbol, t.id));
          else if (openOrders.some(isCancellable) || twaps.length > 0) await attempt(`Orders on ${VENUE_LABEL[venue]} cancelled`, () => source().cancelAll(venue));
          if (kind === "cancel") return;
          const open = positions.filter((p) => p.kind === "perp" || (kind === "flatten" && p.kind === "prediction" && !p.claimable));
          await Promise.all(open.map((p) => attempt(nameOf(p), () => source().placeOrder(venue, closing(p)))));
        }),
      );
      const held = kind === "flatten" ? (await source().pairs()).filter((p) => p.status === "open" || p.status === "unhedged") : [];
      for (const p of held) await attempt(`${p.short.symbol} pair`, () => source().pairClose(p.id));
      if (report.left.length > 0) tell(`Not everything is done:\n- ${report.left.join("\n- ")}`);
      return report;
    },
    async panicAnswer(_id, ok) {
      answer?.(ok);
    },
    onPanicAsk(cb) {
      askers.add(cb);
      return () => void askers.delete(cb);
    },
    async panicSlippageSet() {},
  };
}
