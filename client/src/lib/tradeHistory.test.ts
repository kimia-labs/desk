import { expect, test } from "bun:test";
import { parseCsv } from "@/backtest/csv";
import type { VenueHistory } from "@/gen";
import { afterFee } from "@/lib/fills";
import { periodPnl } from "@/lib/portfolio";
import type { Desk, Fill, JournalEntry } from "@/model";
import { spotSince } from "@/store/journal";
import { dayStart, monthlyPnl, taxCsv, taxRows, type TradeFilter } from "./tradeHistory";

const ALL: TradeFilter = { venue: "all", symbol: "all" };
const at = (iso: string) => Date.parse(iso);
let n = 0;
const fill = (o: Partial<Fill>): Fill => ({ id: `f${n++}`, venue: "phoenix", symbol: "SOL", side: "buy", price: 100, size: 2, feeUsd: 1, pnlUsd: 0, at: 0, ...o });
const swap = (id: string, side: "buy" | "sell", px: number, when: string): JournalEntry => ({ id, at: at(when), venue: "solana", market: { venue: "solana", symbol: "MINT" }, side, size: 10, fillPx: px, fee: 0.5 });

const history: VenueHistory[] = [
  {
    venue: "phoenix",
    from: at("2026-01-15T00:00:00Z"),
    fundingFrom: 0,
    problem: null,
    fills: [
      fill({ at: at("2026-02-01T00:00:00Z") }),
      fill({ at: at("2026-02-03T00:00:00Z"), side: "sell", price: 110, pnlUsd: 20 }),
      fill({ at: at("2026-01-20T00:00:00Z"), symbol: "BTC" }),
      fill({ at: at("2026-02-28T23:59:59Z"), side: "sell" }),
    ],
    funding: [{ symbol: "SOL", payoutUsd: -3, positionSize: 2, at: at("2026-02-02T00:00:00Z") }],
  },
  // Pacifica's PnL is after the fee; this one closes a short
  { venue: "pacifica", from: 0, fundingFrom: 0, problem: null, funding: [], fills: [fill({ venue: "pacifica", at: at("2026-03-01T00:00:00Z"), price: 90, pnlUsd: 19 })] },
];
const entries = [swap("b", "buy", 1, "2026-02-01T00:00:00Z"), swap("s", "sell", 2, "2026-02-02T00:00:00Z"), swap("x", "sell", 2, "2026-03-02T00:00:00Z")];

test("months and tax rows add up to the same numbers as the PnL panel", () => {
  const months = monthlyPnl(history, entries, ALL);
  expect(months.map((m) => [m.month, m.net, m.unknown, m.isPartial])).toEqual([
    ["2026-03", 19, 1, false],
    ["2026-02", 20 - 3 - 3 + 9, 0, false],
    ["2026-01", -1, 0, true],
  ]);
  const panel = periodPnl({
    desk: { venues: [] } as unknown as Desk,
    fills: history.flatMap((h) => h.fills).map(afterFee),
    flows: history.map((h) => ({ venue: h.venue, transfers: [], funding: h.funding })),
    spot: spotSince(entries, 0).usd,
    history: [],
    since: 0,
  });
  const total = (xs: (number | undefined)[]) => xs.reduce<number>((s, x) => s + (x ?? 0), 0);
  expect(total(months.map((m) => m.net))).toBeCloseTo(panel.total);
  expect(total(taxRows(history, entries, ALL).map((r) => r.pnl))).toBeCloseTo(panel.total);
});

test("a closed trade carries its opening fee and funding; what never closed is its own row", () => {
  const rows = taxRows(history, [], ALL);
  expect(rows.map((r) => [r.type, r.symbol, r.proceeds, r.cost, r.fee, r.funding, r.pnl])).toEqual([
    ["Fees and funding, nothing closed", "BTC", undefined, undefined, 1, 0, -1],
    ["Closed trade", "SOL", 220, 200, 2, -3, 15],
    ["Fees and funding, nothing closed", "SOL", undefined, undefined, 1, 0, -1],
    ["Closed trade", "SOL", 200, 180, 1, 0, 19],
  ]);
});

test("spot sales: unknown cost stays empty", () => {
  const [known, unknown] = taxRows([], entries, ALL);
  expect([known.proceeds, known.cost, known.fee, known.pnl]).toEqual([20, 10.5, 0.5, 9]);
  expect([unknown.proceeds, unknown.cost, unknown.pnl]).toEqual([20, undefined, undefined]);
});

test("filters by venue, market and UTC day", () => {
  const ids = (f: Partial<TradeFilter>) => taxRows(history, entries, { ...ALL, ...f }).length;
  expect(ids({ venue: "pacifica" })).toBe(1);
  expect(ids({ symbol: "BTC" })).toBe(1);
  expect(ids({ from: dayStart("2026-02-03"), to: dayStart("2026-02-28") })).toBe(1);
  expect(monthlyPnl(history, entries, { ...ALL, venue: "pacifica" }).map((m) => m.net)).toEqual([19]);
});

test("a market name can't run as a formula in a spreadsheet", () => {
  const { rows } = parseCsv(taxCsv(taxRows([], entries, ALL), () => '=HYPERLINK("http://x")'));
  expect(rows[0][3]).toBe(`'=HYPERLINK("http://x")`);
  expect(rows[0][0]).toBe("2026-02-02T00:00:00.000Z");
});
