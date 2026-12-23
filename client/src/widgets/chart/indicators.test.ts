import { expect, test } from "bun:test";
import { chartIndicators, indicatorId, newIndicator, parseIndicator } from "./indicators";

test("old saved ids keep working", () => {
  expect(parseIndicator("ema20")).toEqual({ kind: "ema", values: [20] });
  expect(parseIndicator("macd")).toEqual({ kind: "macd", values: [12, 26, 9] });
  expect(parseIndicator("nope")).toBeNull();
  expect(parseIndicator("constructor")).toBeNull();
});

test("ids round-trip and broken numbers fall back", () => {
  expect(indicatorId({ kind: "ema", values: [9] })).toBe("ema:9");
  expect(indicatorId(newIndicator("vwap"))).toBe("vwap");
  expect(parseIndicator("bollinger:0:2.5")).toEqual({ kind: "bollinger", values: [20, 2.5] });
  expect(parseIndicator("rsi:1.5")).toEqual({ kind: "rsi", values: [14] });
});

test("two averages get their own length and colour", () => {
  const [a, b] = chartIndicators(["ema:9", "ema:21"]);
  expect([a.inputs.length, b.inputs.length]).toEqual([9, 21]);
  expect(a.inputs.maType).toBe("EMA");
  expect(a.inputs.color).not.toBe(b.inputs.color);
});
