import { expect, test } from "bun:test";
import { timeframeFor, timeframesFor } from "./chartConfig";

test("1s candles only for spot; a saved 1s falls back to 1m elsewhere", () => {
  expect(timeframesFor("spot")[0].value).toBe("1S");
  expect(timeframesFor("perp").some((t) => t.value === "1S")).toBe(false);
  expect(timeframeFor("1S", "spot")).toBe("1S");
  expect(timeframeFor("1S", "perp")).toBe("1");
  expect(timeframeFor("60", "perp")).toBe("60");
});
