import { beforeAll, expect, test } from "bun:test";
import type { Fill, JournalEntry, OrderResult, SpotQuote } from "@/model";

let journal: typeof import("./journal");

beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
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

test("spot realized PnL is FIFO, fees included, unknown when some of it was bought elsewhere", () => {
  const pnl = journal.spotPnl([
    spot("b1", "buy", 1, 10, 1),
    spot("b2", "buy", 1, 20, 2, 2),
    spot("s1", "sell", 1.5, 30, 3, 1),
    spot("s2", "sell", 2, 40, 4),
  ]);
  // s1: 1@10 + 0.5@(20+2 fee) -> 20 + 4 - 1 fee; s2: only 0.5 of 2 was bought here
  expect(pnl.get("s1")).toBe(23);
  expect(pnl.get("s2")).toBeNull();
  expect(pnl.has("b1")).toBe(false);
});

test("record joins the submit note by clientId, once", () => {
  const result: OrderResult = { clientId: "c1", venueOrderId: "v1", status: "filled", filledSize: 2, avgPrice: 101, txSignature: "sig", message: null };
  const timed = { ...result, latencyMs: 412 };
  journal.record({ ...result, clientId: "unknown" });
  journal.noteSubmit("c1", { venue: "phoenix", market: { venue: "phoenix", symbol: "SOL" }, side: "buy", preMid: 100, preMark: 100.5 });
  journal.record(timed);
  journal.record(timed);
  const entries = journal.useJournal.getState().entries;
  expect(entries).toHaveLength(1);
  expect(entries[0]).toMatchObject({ id: "c1", venue: "phoenix", side: "buy", size: 2, fillPx: 101, preMid: 100, preMark: 100.5, txSig: "sig", orderId: "v1", latencyMs: 412 });
});

// partialize, not storage: persist.ts binds whichever localStorage stub the first test file set
test("notes and tags persist", () => {
  journal.useJournal.getState().annotate("c1", { notes: "breakout", tags: ["sol"] });
  const { partialize } = journal.useJournal.persist.getOptions();
  expect(partialize!(journal.useJournal.getState()).notes.c1).toEqual({ notes: "breakout", tags: ["sol"] });
});

test("rows: venue fills carry their PnL, recorded fills on those venues are not doubled", () => {
  const fill: Fill = { id: "f1", venue: "pacifica", symbol: "BTC", side: "sell", price: 50, size: 1, feeUsd: 0.5, pnlUsd: 7, at: 5 };
  const pacificaEntry = { ...spot("p1", "buy", 1, 50, 4), venue: "pacifica" as const };
  const rows = journal.journalRows([fill], [pacificaEntry, spot("b1", "buy", 1, 10, 1), spot("s1", "sell", 1, 12, 6)], ["pacifica"]);
  expect(rows.map((r) => [r.key, r.pnl, r.fee])).toEqual([
    ["s1", 2, undefined],
    ["pacifica:f1", 7, 0.5],
    ["b1", undefined, undefined],
  ]);
});

const fillOf = (id: string, f: Partial<Fill>): Fill => ({ id, venue: "phoenix", symbol: "SOL", side: "buy", price: 100, size: 1, feeUsd: 0.1, at: 5, ...f });
const sent = (id: string, e: Partial<JournalEntry>): JournalEntry => ({ ...spot(id, "buy", 1, 100, 5), venue: "phoenix", market: { venue: "phoenix", symbol: "SOL" }, ...e });

test("rows: a recorded Phoenix trade shows once, keeps its key, and stays until the venue lists it", () => {
  const fills = [fillOf("f1", { txSig: "A" }), fillOf("f2", { txSig: "A" }), fillOf("f3", { txSig: "B" })];
  const keys = journal.journalRows(fills, [sent("a", { txSig: "A" }), sent("new", { txSig: "C", at: 9 })], ["phoenix"]).map((r) => r.key);
  expect(keys).toEqual(["new", "a", "phoenix:f2", "phoenix:f3"]);
});

test("rows: recorded trades stay while their venue is down", () => {
  const p = sent("p", { venue: "pacifica" });
  expect(journal.journalRows([], [p], ["phoenix"]).map((r) => r.key)).toEqual(["p"]);
  expect(journal.journalRows([], [p], ["phoenix", "pacifica"])).toEqual([]);
});

test("rows: recorded trades older than a full page stay, newer ones are the venue's word", () => {
  const page = Array.from({ length: 100 }, (_, i) => fillOf(`f${i}`, { venue: "pacifica", at: 1_000 + i }));
  const rows = journal.journalRows(page, [sent("old", { venue: "pacifica", at: 10 }), sent("inside", { venue: "pacifica", at: 1_050 })], ["pacifica"]);
  expect(rows).toHaveLength(101);
  expect(rows.at(-1)!.key).toBe("old");
});

test("fee: summed from the order's venue fills, unknown until they cover it", () => {
  const e = sent("e", { venue: "pacifica", orderId: "7", size: 3 });
  const part = fillOf("1", { venue: "pacifica", orderId: "7", size: 1 });
  expect(journal.entryFee(e, [part])).toBeUndefined();
  expect(journal.entryFee(e, [part, fillOf("2", { venue: "pacifica", orderId: "7", size: 2, feeUsd: 0.2 }), fillOf("3", { venue: "pacifica", orderId: "8" })])).toBeCloseTo(0.3);
  expect(journal.entryFee(sent("x", {}), [fillOf("1", {})])).toBeUndefined();
});

test("each wallet sees only its own entries; old ones go to the oldest wallet, once", async () => {
  const { useAccount } = await import("./account");
  const info = (id: string) => ({ id, name: id, pubkey: `pk-${id}`, kind: "key" as const, active: true, needsBackup: false });
  const wallet = { kind: "key" as const, storage: "file" as const, passwordSet: true, touchId: false };
  journal.useJournal.setState({ entries: [spot("old", "buy", 1, 10, 1), { ...spot("mine", "buy", 1, 10, 2), wallet: "pk-w2" }] });
  journal.claimOldEntries({ kind: "none", wallets: [], storage: "file", passwordSet: false, touchId: false });
  expect(journal.useJournal.getState().entries[0].wallet).toBeUndefined();
  journal.claimOldEntries({ ...wallet, pubkey: "pk-w2", wallets: [info("main"), info("w2")] });
  journal.claimOldEntries({ ...wallet, pubkey: "pk-w2", wallets: [info("w2")] });
  const ids = (pubkey?: string) => journal.entriesOf(journal.useJournal.getState().entries, pubkey).map((e) => e.id);
  expect(ids("pk-main")).toEqual(["old"]);
  expect(ids("pk-w2")).toEqual(["mine"]);
  expect(ids(undefined)).toEqual([]);

  // tagged when it is sent, not when the answer comes
  useAccount.setState({ wallet: { ...wallet, pubkey: "pk-main", wallets: [info("main")] } });
  journal.noteSubmit("sent", { venue: "phoenix", market: { venue: "phoenix", symbol: "SOL" }, side: "buy" });
  useAccount.setState({ wallet: { ...wallet, pubkey: "pk-w2", wallets: [info("w2")] } });
  journal.record({ clientId: "sent", venueOrderId: null, status: "filled", filledSize: 1, avgPrice: 1, txSignature: null, message: null });
  expect(ids("pk-main")).toEqual(["old", "sent"]);
  useAccount.setState({ wallet: { kind: "none", wallets: [], storage: "file", passwordSet: false, touchId: false } });
});

test("spot in a period: sells with an unknown cost are counted apart", () => {
  const entries = [spot("b", "buy", 1, 10, 1), spot("early", "sell", 0.5, 20, 2), spot("s", "sell", 0.5, 12, 5), spot("x", "sell", 3, 9, 6)];
  expect(journal.spotSince(entries, 3)).toEqual({ usd: 1, unknown: 1 });
});

test("a swap's network fee is recorded and lowers its PnL", () => {
  journal.useJournal.setState({ entries: [] });
  journal.noteSubmit("q", { venue: "solana", market: { venue: "solana", symbol: "MINT" }, side: "sell" });
  journal.record({ clientId: "q", venueOrderId: null, status: "filled", filledSize: 1, avgPrice: 12, txSignature: "s", message: null, feeUsd: 0.25 });
  const [e] = journal.useJournal.getState().entries;
  expect(e.fee).toBe(0.25);
  expect(journal.spotPnl([spot("b", "buy", 1, 10, 1), e]).get("q")).toBe(1.75);
  journal.useJournal.setState({ entries: [] });
});

const SOL = "So11111111111111111111111111111111111111112";
const quoteFor = (inMint: string, outMint: string) => ({ inMint, outMint }) as SpotQuote;

test("a swap's side comes from the real USDC mint, and SOL is money unless USDC is on the other side", async () => {
  const rust = await Bun.file(new URL("../../../crates/jup-predict/src/lib.rs", import.meta.url)).text();
  const usdc = /USDC_MINT: &str = "(\w+)"/.exec(rust)![1];
  expect(journal.swapSide(quoteFor(usdc, "MINT"))).toEqual({ side: "buy", mint: "MINT" });
  expect(journal.swapSide(quoteFor("MINT", usdc))).toEqual({ side: "sell", mint: "MINT" });
  expect(journal.swapSide(quoteFor(SOL, "MINT"))).toEqual({ side: "buy", mint: "MINT" });
  expect(journal.swapSide(quoteFor("MINT", SOL))).toEqual({ side: "sell", mint: "MINT" });
  expect(journal.swapSide(quoteFor(usdc, SOL))).toEqual({ side: "buy", mint: SOL });
  expect(journal.swapSide(quoteFor(SOL, usdc))).toEqual({ side: "sell", mint: SOL });
});
