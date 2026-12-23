import { expect, test } from "bun:test";
import type { Desk, Position, PoolInfo } from "@/model";
import { concentration, exposures, predictionMaxLoss } from "./exposure";

const pos = (p: Partial<Position>): Position => ({ venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 0, equityUsd: 0, ...p });
const desk = (positions: Position[]): Desk => ({ totalEquityUsd: 0, uPnl: 0, venues: [{ venue: "pacifica", status: "ok", equityUsd: 0, uPnl: 0, positions, openOrders: [] }] });
const pool = (p: Partial<PoolInfo>): PoolInfo => ({ address: "P", dex: "orca", name: "", baseMint: "B", baseSymbol: "BASE", quoteMint: "Q", quoteSymbol: "QUOTE", priceUsd: 2, ...p });

test("perp side × size × mark, prediction excluded, same asset merged", () => {
  const d = desk([pos({ size: 10, mark: 150 }), pos({ symbol: "BTC", side: "short", size: 0.1, mark: 100_000 }), pos({ kind: "prediction", side: "yes", size: 50, entry: 0.4 })]);
  const lp = [{ protocol: "orca" as const, pool: "P", positionId: "x", amountBase: 100, amountQuote: 50, valueUsd: 300 }];
  const holdings = { rows: [{ mint: "B", symbol: "BASE", name: "", amount: 10, valueUsd: 20 }] };
  expect(exposures({ desk: d, holdings, lp, pools: [pool({ poolType: "clmm" })] }).map((e) => [e.market.symbol, e.usd])).toEqual([
    ["SOL", 1500],
    ["BTC", -10_000],
    ["B", 220],
  ]);
  expect(predictionMaxLoss(d)).toBe(20);
});

test("cpmm LP is value / 2 per token", () => {
  const lp = [{ protocol: "orca" as const, pool: "P", positionId: "x", amountBase: 100, amountQuote: 50, valueUsd: 300 }];
  expect(exposures({ desk: desk([]), lp, pools: [pool({ poolType: "cpmm" })] }).map((e) => e.usd)).toEqual([150, 150]);
});

test("net, gross, concentration", () => {
  const c = concentration([
    { market: { venue: "pacifica", symbol: "A" }, usd: 300 },
    { market: { venue: "pacifica", symbol: "B" }, usd: -100 },
  ]);
  expect(c).toEqual({ net: 200, gross: 400, top: 0.75, hhi: 0.625 });
});
