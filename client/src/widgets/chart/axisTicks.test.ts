import { expect, test } from "bun:test";
import type { PriceAxisTickContext } from "@luxalgo/vela";
import { ticksClearOf } from "./axisTicks";

const ctx = (kind: "price" | "study") =>
  ({
    pane: { id: "p", kind },
    fontSize: 11,
    priceToY: (p: number) => (200 - p) * 20, // 1 price unit = 20px; clearance = 17px
    defaults: [100, 101, 102, 104].map((price) => ({ price, label: String(price) })),
  }) as unknown as PriceAxisTickContext;

test("ticksClearOf drops ticks under the last-price tag", () => {
  const ticks = ticksClearOf(101.5)(ctx("price"));
  expect(ticks?.map((t) => t.price)).toEqual([100, 104]);
});

test("ticksClearOf leaves study panes on built-in ticks", () => {
  expect(ticksClearOf(101.5)(ctx("study"))).toBeNull();
});
