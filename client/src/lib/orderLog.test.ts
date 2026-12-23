import { expect, test } from "bun:test";
import { parseCsv } from "@/backtest/csv";
import { mockSource } from "@/data/mock";
import type { OrderLogEntry } from "@/gen";
import { filterLog, orderLogCsv } from "./orderLog";

const entry = (o: Partial<OrderLogEntry>): OrderLogEntry => ({ id: "1", at: 0, from: "ticket", wallet: "A", venue: "phoenix", action: "place", symbol: "SOL", what: "buy 1 at 100", clientId: "c", outcome: "accepted", answer: null, venueOrderId: null, txSignature: null, latencyMs: null, ...o });

test("filters by wallet, venue, place and outcome", () => {
  const log = [entry({}), entry({ wallet: "B" }), entry({ from: "panic", outcome: "refused" })];
  const all = { venue: "all", from: "all", outcome: "all" };
  expect(filterLog(log, all)).toHaveLength(3);
  expect(filterLog(log, { ...all, wallet: "A" })).toHaveLength(2);
  expect(filterLog(log, { ...all, wallet: "A", from: "panic", outcome: "refused", venue: "phoenix" })).toHaveLength(1);
  expect(filterLog(log, { ...all, venue: "pacifica" })).toHaveLength(0);
});

test("a venue's answer can't run as a formula in a spreadsheet", () => {
  const { columns, rows } = parseCsv(orderLogCsv([entry({ answer: "=1+1", latencyMs: 12 })]));
  expect(rows[0][columns.indexOf("answer")]).toBe("'=1+1");
  expect(rows[0][columns.indexOf("latency_ms")]).toBe("12");
});

test("the mock logs a refused cancel and where it came from", async () => {
  await mockSource.cancelOrder("phoenix", "SOL", "none", "chart").catch(() => {});
  const [last] = await mockSource.orderLog();
  expect(last).toMatchObject({ action: "cancel", from: "chart", outcome: "refused", answer: "Order not found" });
});
