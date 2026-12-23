import { expect, test } from "bun:test";
import { parseCsv } from "@/backtest/csv";
import type { JournalRow } from "@/store/journal";
import { tradesCsv } from "./tradesCsv";

const row = (r: Partial<JournalRow>): JournalRow => ({ key: "k", id: "1", at: 0, venue: "phoenix", symbol: "SOL", side: "sell", size: 2, px: 1.5, ...r });
const only = (r: Partial<JournalRow>, name = "SOL-PERP") => {
  const { columns, rows } = parseCsv(tradesCsv([row(r)], () => name));
  return Object.fromEntries(columns.map((c, i) => [c, rows[0][i]]));
};

test("a trade: ISO UTC time, numbers bare, negatives stay numbers", () => {
  expect(only({ at: 1_748_779_200_250, fee: 0.04, pnl: -1.5, txSig: "sig" })).toEqual({
    time_utc: "2025-06-01T12:00:00.250Z",
    venue: "Phoenix",
    market: "SOL-PERP",
    symbol: "SOL",
    side: "sell",
    size: "2",
    price: "1.5",
    notional_usd: "3",
    fee_usd: "0.04",
    realized_pnl_usd: "-1.5",
    id: "1",
    tx_signature: "sig",
  });
});

test("unknown fee, PnL and signature are empty, not 0", () => {
  expect(only({})).toMatchObject({ fee_usd: "", realized_pnl_usd: "", tx_signature: "" });
  expect(only({ fee: 0, pnl: 0 })).toMatchObject({ fee_usd: "0", realized_pnl_usd: "0" });
});

test("quotes commas, quotes and newlines", () => {
  const name = 'Will "X",\nor Y?';
  expect(tradesCsv([row({})], () => name)).toContain('"Will ""X"",\nor Y?"');
  expect(only({}, name).market).toBe(name);
});

test("text that a spreadsheet would run is neutralised", () => {
  for (const name of ["=HYPERLINK(1)", "+1", "-1", "@SUM(A1)", "\t=1", "\r=1"]) expect(only({}, name).market).toBe(`'${name}`);
  expect(only({ symbol: '=A1,"x"' }).symbol).toBe(`'=A1,"x"`);
});

test("no trades: header only", () => {
  expect(parseCsv(tradesCsv([], () => ""))).toMatchObject({ rows: [] });
});
