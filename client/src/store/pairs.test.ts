import { afterAll, beforeAll, expect, test } from "bun:test";
import { toast } from "sonner";
import type { PairState } from "@/gen";

const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: { getItem: (k: string) => memory.get(k) ?? null, setItem: (k: string, v: string) => memory.set(k, v), removeItem: (k: string) => memory.delete(k) },
});
const data = await import("@/data/source");
const { useAccount } = await import("@/store/account");
const { checkAlerts } = await import("./pairs");

let restore: () => void;
beforeAll(async () => {
  await data.initSource("mock");
  const [source, alertSend, account] = [data.source, data.source.alertSend, useAccount.getState()];
  restore = () => {
    source.alertSend = alertSend;
    useAccount.setState(account, true);
  };
});
afterAll(() => restore());

test("a pair that lost a leg is sent as an alert once, and its toast stays", async () => {
  const sent: string[] = [];
  data.source.alertSend = async (text) => void sent.push(text);
  useAccount.setState({ desk: { totalEquityUsd: 0, uPnl: 0, venues: [] } });
  const leg = (venue: "pacifica" | "phoenix") => ({ venue, symbol: "SOL", size: "1", entry: 100, fundingUsd: 0, fundingEstimated: false });
  const hedge = { venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 1, equityUsd: 1 } as const;
  useAccount.setState({ desk: { totalEquityUsd: 0, uPnl: 0, venues: [{ venue: "pacifica", status: "ok", equityUsd: 0, uPnl: 0, positions: [hedge], openOrders: [] }] } });
  const pair = { id: "p-alert", long: leg("pacifica"), short: leg("phoenix"), status: "open", openedAt: 0 } as unknown as PairState;
  checkAlerts([pair]);
  checkAlerts([pair]);
  await Promise.resolve();
  expect(sent).toHaveLength(1);
  expect(sent[0]).toContain("hedge drifted");
  const shown = toast.getHistory().find((t) => t.id === "pair-p-alert-drift");
  expect(shown && "duration" in shown && shown.duration).toBe(Infinity);
});
