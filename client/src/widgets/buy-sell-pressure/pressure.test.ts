import { expect, test } from "bun:test";
import type { PoolWindow } from "@/model";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { PressureTable } from ".";
import { pressure } from "./pressure";

const w = (window: string, extra: Partial<PoolWindow> = {}): PoolWindow => ({
  window, buys: 0, sells: 0, buyers: 0, sellers: 0, buyUsd: 0, sellUsd: 0, ...extra,
});

test("usd and buyer ratios per window; empty window has none", () => {
  expect(pressure(w("m5", { buyUsd: 300, sellUsd: 100, buyers: 1, sellers: 3 }))).toEqual({ window: "m5", usd: 0.75, buyers: 0.25 });
  expect(pressure(w("h24"))).toEqual({ window: "h24", usd: undefined, buyers: undefined });
});

test("all 6 windows render", () => {
  const windows = ["m5", "m15", "m30", "h1", "h6", "h24"];
  const html = renderToStaticMarkup(createElement(PressureTable, { stats: { pool: "P", at: 0, windows: windows.map((x) => w(x, { buyUsd: 1, sellUsd: 3 })) } }));
  for (const x of windows) expect(html).toContain(`>${x}<`);
  expect(html).toContain("Buy USD 25%");
});
