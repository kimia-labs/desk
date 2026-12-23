import { beforeAll, expect, test } from "bun:test";
import type { Desk } from "@/model";

let account: typeof import("./account");
beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  account = await import("./account");
});

const tokens = [
  { mint: "a", amount: 2, usd: 30 },
  { mint: "b", amount: 9, usd: null },
];
const desk = (status: string, collateralUsd?: number) => ({ totalEquityUsd: 100, uPnl: 0, venues: [{ venue: "phoenix", status, equityUsd: 100, uPnl: 0, positions: [], openOrders: [], collateralUsd }] }) as unknown as Desk;

test("wallet value: tokens count, a missing SOL price makes it partial, not $0", () => {
  const w = account.walletUsd({ sol: 2, usdc: 10 }, tokens, 100);
  expect(w).toMatchObject({ usd: 240, isPartial: false, tokensUsd: 30, unpriced: 1 });
  expect(account.walletUsd({ sol: 2, usdc: 10 }, tokens, undefined).isPartial).toBe(true);
  expect(account.walletUsd({ sol: 0, usdc: 10 }, tokens, undefined).isPartial).toBe(false);
  expect(account.walletUsd({ sol: 2, usdc: 10 }, null, 100)).toMatchObject({ usd: 210, isPartial: true });
  expect(account.walletUsd(null, tokens, 100)).toMatchObject({ usd: null, isPartial: true });
});

test("total: a dash until something is known, partial while a venue was never read", () => {
  const wallet = { usd: 5, isPartial: false };
  expect(account.totalText(account.totalUsd(null, { usd: null, isPartial: true }))).toBe("—");
  expect(account.totalText(account.totalUsd(desk("ok", 100), wallet))).toBe("$105.00");
  expect(account.totalText(account.totalUsd(desk("disconnected"), wallet))).toBe("$105.00 partial");
  // not onboarded: nothing there to miss
  expect(account.totalUsd(desk("needs_key"), wallet).isPartial).toBe(false);
});
