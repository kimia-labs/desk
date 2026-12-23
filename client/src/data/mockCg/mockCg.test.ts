import { afterEach, expect, test } from "bun:test";
import { mockCg, setCgState } from ".";
import { FARTCOIN, POOLS } from "./tokens";

afterEach(() => setCgState("data"));

test("data, empty and off states", async () => {
  expect((await mockCg.tokenOverview(FARTCOIN)).market.name).toBe("FARTCOIN-SPOT");
  expect(await mockCg.spotSearch("fart")).toHaveLength(1);

  setCgState("empty");
  expect(await mockCg.tokenPools(FARTCOIN)).toEqual([]);
  await expect(mockCg.tokenOverview(FARTCOIN)).rejects.toMatchObject({ code: "not_found" });

  setCgState("off");
  await expect(mockCg.derivatives()).rejects.toMatchObject({ kind: "rejected", code: "coingecko_off" });
  expect(await mockCg.cgStatus()).toEqual({ status: "off" });
});

test("wallets in fixtures are synthetic", async () => {
  const pool = POOLS[0].address;
  const wallets = [
    ...(await mockCg.topTraders(FARTCOIN)).map((t) => t.address),
    ...(await mockCg.poolTrades(pool)).map((t) => t.trader),
    ...(await mockCg.tokenHolders(FARTCOIN)).top.filter((h) => !h.isPool).map((h) => h.address),
  ];
  expect(wallets.length).toBeGreaterThan(0);
  for (const w of wallets) expect(w).toStartWith("Synth");
});

test("a spot quote swaps once", async () => {
  const fee = { level: "off", maxLamports: 0 } as const;
  const q = await mockCg.spotQuote({ mint: FARTCOIN, side: "buy", size: { unit: "usd", value: "100" }, slippageBps: 50 });
  expect(q.costUsd).toBeCloseTo(q.inUsd - q.outAmount * q.refPx);
  expect((await mockCg.spotSwap(q.quoteId, fee, false)).status).toBe("filled");
  await expect(mockCg.spotSwap(q.quoteId, fee, false)).rejects.toMatchObject({ code: "quote_expired" });
});
