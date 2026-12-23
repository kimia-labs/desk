import { expect, test } from "bun:test";
import { placeLabels, slotText, type LabelSlot } from "./labelSlots";

const LABEL_PX = 17;
const view = { height: 400, priceToY: (price: number) => 400 - price };
const at = (...prices: number[]) => prices.map((price, i) => ({ id: String(i), price }));
const top = (price: number, s: LabelSlot) => {
  const y = view.priceToY(price);
  return s.side === "above" ? y - 4 - (s.lift + 1) * LABEL_PX : y + 4 + s.lift * LABEL_PX;
};
const noneOverlap = (prices: number[]) => {
  const slots = placeLabels(at(...prices), view);
  const tops = prices.map((p, i) => top(p, slots.get(String(i))!)).sort((a, b) => a - b);
  return tops.every((t, i) => i === 0 || t - tops[i - 1] >= LABEL_PX) && tops[0] >= 0 && tops[tops.length - 1] + LABEL_PX <= view.height;
};

test("lines far apart keep Vela's spot", () => {
  expect([...placeLabels(at(100, 200), view).values()]).toEqual([{ side: "above", lift: 0 }, { side: "above", lift: 0 }]);
});

test("two nearby lines: the upper label goes above, the lower below", () => {
  const slots = placeLabels(at(200, 205), view);
  expect(slots.get("1")).toEqual({ side: "above", lift: 0 });
  expect(slots.get("0")).toEqual({ side: "below", lift: 0 });
});

test("clusters, equal prices and pane edges never overlap", () => {
  for (const prices of [[200, 200], [200, 203, 206], [200, 201, 202, 203], [396, 398, 400], [0, 2, 4], [200, 217]]) expect(noneOverlap(prices)).toBe(true);
});

test("off-screen lines take no room; no scale yet = defaults", () => {
  expect(placeLabels(at(200, 9_000), view).get("0")).toEqual({ side: "above", lift: 0 });
  expect(placeLabels(at(200, 201), null).get("0")).toEqual({ side: "above", lift: 0 });
});

test("blank lines sit between the text and its line", () => {
  expect(slotText("TP", { side: "above", lift: 1 })).toBe("TP\n");
  expect(slotText("TP", { side: "below", lift: 2 })).toBe("\n\nTP");
});
