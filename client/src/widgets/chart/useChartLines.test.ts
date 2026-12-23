import { expect, test } from "bun:test";
import { isLineClone } from "./useChartLines";

const labels = ["Limit 1.2", "TP"];

test("a copied order line is a clone", () => {
  expect(isLineClone({ type: "hline", text: { value: "TP" } }, labels)).toBe(true);
  expect(isLineClone({ type: "hline", text: { value: "\nTP" } }, labels)).toBe(true);
});

test("the user's own drawings are not clones", () => {
  expect(isLineClone({ type: "hline", text: undefined }, labels)).toBe(false);
  expect(isLineClone({ type: "hline", text: { value: "support" } }, labels)).toBe(false);
  expect(isLineClone({ type: "trendline", text: { value: "TP" } }, labels)).toBe(false);
});
