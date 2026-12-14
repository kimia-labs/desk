import { beforeAll, expect, test } from "bun:test";
import type { Fill, JournalEntry, OrderResult } from "@/model";

let journal: typeof import("./journal");
const saved = new Map<string, string>();

beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= {
    getItem: (k: string) => saved.get(k) ?? null,
    setItem: (k: string, v: string) => saved.set(k, v),
    removeItem: (k: string) => saved.delete(k),
  } as never;
  journal = await import("./journal");
});

const spot = (id: string, side: "buy" | "sell", size: number, fillPx: number, at: number, fee = 0): JournalEntry => ({
  id,
  at,
  venue: "solana",
  market: { venue: "solana", symbol: "MINT" },
  side,
  size,
  fillPx,
  fee,
});

test("spot realized PnL is FIFO, fees included, unmatched sells ignored", () => {
  const pnl = journal.spotPnl([
    spot("b1", "buy", 1, 10, 1),
    spot("b2", "buy", 1, 20, 2, 2),
    spot("s1", "sell", 1.5, 30, 3, 1),
    spot("s2", "sell", 2, 40, 4),
  ]);
  // s1: 1@10 + 0.5@(20+2 fee) -> 20 + 4 - 1 fee; s2: 0.5 left @22 -> 9, the rest has no cost basis
  expect(pnl.get("s1")).toBe(23);
  expect(pnl.get("s2")).toBe(9);
  expect(pnl.has("b1")).toBe(false);
});

test("record joins the submit note by clientId, once", () => {
  const result: OrderResult = { clientId: "c1", venueOrderId: "v1", status: "filled", filledSize: 2, avgPrice: 101, txSignature: "sig", message: null };
  journal.record({ ...result, clientId: "unknown" });
  journal.noteSubmit("c1", { venue: "phoenix", market: { venue: "phoenix", symbol: "SOL" }, side: "buy", preMid: 100, preMark: 100.5 });
  journal.record(result);
  journal.record(result);
  const entries = journal.useJournal.getState().entries;
  expect(entries).toHaveLength(1);
  expect(entries[0]).toMatchObject({ id: "c1", venue: "phoenix", side: "buy", size: 2, fillPx: 101, preMid: 100, preMark: 100.5, txSig: "sig" });
});

test("notes and tags persist", async () => {
  journal.useJournal.getState().annotate("c1", { notes: "breakout", tags: ["sol"] });
  const stored = await journal.useJournal.persist.getOptions().storage!.getItem("journal");
  expect((stored!.state as { notes: Record<string, unknown> }).notes.c1).toEqual({ notes: "breakout", tags: ["sol"] });
});

test("rows: venue fills carry their PnL, recorded fills on those venues are not doubled", () => {
  const fill: Fill = { id: "f1", venue: "pacifica", symbol: "BTC", side: "sell", price: 50, size: 1, feeUsd: 0.5, pnlUsd: 7, at: 5 };
  const pacificaEntry = { ...spot("p1", "buy", 1, 50, 4), venue: "pacifica" as const };
  const rows = journal.journalRows([fill], [pacificaEntry, spot("b1", "buy", 1, 10, 1), spot("s1", "sell", 1, 12, 6)], ["pacifica"]);
  expect(rows.map((r) => [r.key, r.pnl, r.fee])).toEqual([
    ["s1", 2, 0],
    ["pacifica:f1", 7, 0.5],
    ["b1", undefined, 0],
  ]);
});
