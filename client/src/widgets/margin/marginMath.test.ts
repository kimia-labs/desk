import { expect, test } from "bun:test";
import type { Position } from "@/model";
import { closestToLiquidation, liqHealth, marginUsagePct, usageHealth } from "./marginMath";

const position = (extra: Partial<Position>): Position => ({
  venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 10, equityUsd: 10, ...extra,
});

test("marginUsagePct is used / equity, clamped, null without equity", () => {
  expect(marginUsagePct({ equityUsd: 200, marginUsedUsd: 50 })).toBe(25);
  expect(marginUsagePct({ equityUsd: 100, marginUsedUsd: 150 })).toBe(100);
  expect(marginUsagePct({ equityUsd: 100 })).toBe(0);
  expect(marginUsagePct({ equityUsd: 0, marginUsedUsd: 5 })).toBeNull();
});

test("health thresholds", () => {
  expect(usageHealth(10)).toBe("ok");
  expect(usageHealth(50)).toBe("warn");
  expect(usageHealth(80)).toBe("danger");
  expect(liqHealth(0.5)).toBe("ok");
  expect(liqHealth(0.1)).toBe("warn");
  expect(liqHealth(0.05)).toBe("danger");
});

test("closestToLiquidation picks the smallest distance, skips missing liq and predictions", () => {
  const far = position({ symbol: "BTC", liqPx: 50 });
  const near = position({ symbol: "ETH", side: "short", liqPx: 110 });
  const noLiq = position({ symbol: "JUP" });
  const prediction = position({ kind: "prediction", liqPx: 99 });
  expect(closestToLiquidation([far, near, noLiq, prediction])).toEqual({ position: near, distance: 0.1 });
  expect(closestToLiquidation([noLiq])).toBeNull();
});
