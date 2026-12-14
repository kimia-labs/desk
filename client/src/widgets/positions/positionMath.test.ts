import { expect, test } from "bun:test";
import type { Position } from "@/model";
import { liqDistance, roe, splitPositions, tpslError } from "./positionMath";

test("tpslError: long TP > mark, SL < mark; short inverse; mark itself rejected", () => {
  expect(tpslError("takeProfit", 110, 100, "long")).toBeNull();
  expect(tpslError("takeProfit", 90, 100, "long")).toBe("Must be above mark");
  expect(tpslError("stopLoss", 90, 100, "long")).toBeNull();
  expect(tpslError("stopLoss", 100, 100, "long")).toBe("Must be below mark");
  expect(tpslError("takeProfit", 90, 100, "short")).toBeNull();
  expect(tpslError("stopLoss", 90, 100, "short")).toBe("Must be above mark");
  expect(tpslError("takeProfit", 0, 100, "long")).toBe("Enter a price above 0");
  expect(tpslError("takeProfit", Number.NaN, 100, "long")).toBe("Enter a price above 0");
});

test("liqDistance: |mark − liq| / mark, null without liq", () => {
  expect(liqDistance({ mark: 100, liqPx: 80 })).toBeCloseTo(0.2);
  expect(liqDistance({ mark: 100, liqPx: 125 })).toBeCloseTo(0.25);
  expect(liqDistance({ mark: 100 })).toBeNull();
  expect(liqDistance({ mark: 0, liqPx: 80 })).toBeNull();
});

test("roe: signed uPnl / margin, null without margin", () => {
  expect(roe({ uPnl: 5, margin: 50 })).toBeCloseTo(0.1);
  expect(roe({ uPnl: -5, margin: 50 })).toBeCloseTo(-0.1);
  expect(roe({ uPnl: 5, margin: 0 })).toBeNull();
});

test("splitPositions: spot rows never reach perps", () => {
  const rows = (["perp", "spot", "prediction"] as const).map((kind) => ({ kind }) as Position);
  const { perps, predictions } = splitPositions(rows);
  expect(perps.map((r) => r.kind)).toEqual(["perp"]);
  expect(predictions.map((r) => r.kind)).toEqual(["prediction"]);
});
