import { expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { Market } from "@/model";
import { SpotTicket } from ".";

const bonk = { id: "solana:BONK", venue: "solana", kind: "spot", symbol: "BONK", name: "BONK-SPOT", address: "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263" } as Market;

test("spot ticket is a swap: no leverage, TP/SL or reduce-only", () => {
  const html = renderToStaticMarkup(createElement(SpotTicket, { id: "t", market: bonk }));
  expect(html).toContain("Spend");
  expect(html).not.toMatch(/leverage|take profit|stop loss|reduce/i);
  expect(html).toMatch(/\$100.*Max slippage.*Custom.*Priority fee.*Fast/s);
});

test("SOL can pay and be paid out, except for SOL itself", () => {
  const sol = { ...bonk, symbol: "SOL", name: "SOL-SPOT", address: "So11111111111111111111111111111111111111112" } as Market;
  const render = (market: Market) => renderToStaticMarkup(createElement(SpotTicket, { id: "t", market }));
  expect(render(bonk)).toContain("Pay with SOL");
  expect(render(sol)).not.toContain("Pay with");
});
