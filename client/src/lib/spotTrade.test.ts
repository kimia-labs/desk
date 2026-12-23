import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { SentOrder, SwapCheck } from "@/gen";
import { initSource, source } from "@/data/source";
import { FARTCOIN, addr } from "@/data/mockCg/tokens";
import { noteAge } from "@/lib/oldData";
import { useAccount } from "@/store/account";
import { swapSide, useJournal } from "@/store/journal";
import { useSettings } from "@/store/settings";
import { extraLamports } from "@/store/swapProtection";
import { quickBuy, settleSwaps, shareOf, spendableSol, useUnconfirmedSwaps } from "./spotTrade";

await initSource("mock");

const filled = async (clientId: string) => ({ clientId, status: "filled", filledSize: 1, avgPrice: 1, latencyMs: 1 }) as SentOrder;
const token = { mint: FARTCOIN, ticker: "FARTCOIN" };
let swap = spyOn(source, "spotSwap");

beforeEach(() => {
  swap = spyOn(source, "spotSwap").mockImplementation(filled);
  useSettings.setState({ quickBuyUsd: 50 });
});
afterEach(() => {
  swap.mockRestore();
  useSettings.setState({ quickBuyUsd: null });
  useAccount.setState({ walletBalances: null });
  useJournal.setState({ entries: [] });
});

test("quick buy is off until an amount is set", async () => {
  useSettings.setState({ quickBuyUsd: null });
  await quickBuy(token);
  expect(swap).not.toHaveBeenCalled();
});

test("a double click buys once, with the user's fee cap and the freeze check on", async () => {
  await Promise.all([quickBuy(token), quickBuy(token)]);
  expect(swap).toHaveBeenCalledTimes(1);
  expect(swap.mock.calls[0].slice(1)).toEqual([useSettings.getState().spotFee, true, "quick_buy"]);
  await quickBuy(token);
  expect(swap).toHaveBeenCalledTimes(2);
});

test("freezable, unsellable and unchecked tokens are not bought", async () => {
  await quickBuy({ mint: addr("NearlyMint"), ticker: "NEARLY" });
  await quickBuy({ mint: addr("GradMint"), ticker: "GRAD" });
  const safe = source.tokenSafety(FARTCOIN);
  const safety = spyOn(source, "tokenSafety").mockRejectedValue(new Error("down"));
  await quickBuy(token);
  const old = { ...(await safe) };
  noteAge("/v1/cg/tokens/x/safety", old, new Headers({ "x-desk-old": "7200", "retry-after": "1" }));
  safety.mockResolvedValue(old);
  await quickBuy(token);
  safety.mockRestore();
  expect(swap).not.toHaveBeenCalled();
});

test("a buy that loses too much at once, or that the wallet can't pay, stops", async () => {
  const good = await source.spotQuote({ mint: FARTCOIN, side: "buy", size: { unit: "usd", value: "50" }, slippageBps: 50 });
  const quote = spyOn(source, "spotQuote").mockResolvedValue({ ...good, costUsd: 5.01 });
  await quickBuy(token);
  quote.mockRestore();
  useAccount.setState({ walletBalances: { sol: 1, usdc: 49 } });
  await quickBuy(token);
  expect(swap).not.toHaveBeenCalled();
});

test("selling everything uses the exact balance", () => {
  expect(shareOf("12345678901234.56789", 5, 100)).toBe("12345678901234.56789");
  expect(shareOf("0.0000002", 8, 50)).toBe("0.00000010");
  expect(shareOf("1250.5", 6, 25)).toBe("312.625000");
});

test("the mock draws spot candles", async () => {
  const now = Math.floor(Date.now() / 1000);
  expect((await source.candles("solana", FARTCOIN, "1h", now - 500 * 3600, now)).length).toBeGreaterThan(400);
});

test("an unconfirmed swap reaches the journal once it lands, once, and is then forgotten", async () => {
  const quote = await source.spotQuote({ mint: FARTCOIN, side: "buy", size: { unit: "usd", value: "50" }, slippageBps: 50 });
  const landed = { ...(await filled(quote.quoteId)), filledSize: 40, avgPrice: 1.25, feeUsd: 0.01, latencyMs: null, txSignature: "sig" };
  const check = (outcome: SwapCheck["outcome"]): SwapCheck => ({ quote, sentAt: 7, txSignature: "sig", outcome, result: outcome === "filled" ? landed : null, auto: false });
  const before = useAccount.getState().wallet;
  useAccount.setState({ wallet: { ...before, kind: "key", pubkey: "me" } });
  const hydrated = spyOn(useJournal.persist, "hasHydrated").mockReturnValue(true);
  const rust = spyOn(source, "spotUnconfirmed").mockResolvedValue([check("pending")]);
  await settleSwaps();
  expect(useJournal.getState().entries).toEqual([]);
  expect(useUnconfirmedSwaps.getState().waiting).toBe(1);
  rust.mockResolvedValue([check("filled")]);
  await settleSwaps();
  await settleSwaps();
  expect(useJournal.getState().entries).toHaveLength(1);
  expect(useJournal.getState().entries[0]).toMatchObject({ id: quote.quoteId, at: 7, side: "buy", size: 40, fillPx: 1.25, fee: 0.01, wallet: "me", market: { venue: "solana", symbol: FARTCOIN } });
  expect(rust.mock.lastCall).toEqual([[quote.quoteId]]);
  expect(useUnconfirmedSwaps.getState().waiting).toBe(0);
  // dropped: told, not journaled
  rust.mockResolvedValue([{ ...check("dropped"), quote: { ...quote, quoteId: "gone" } }]);
  await settleSwaps();
  expect(useJournal.getState().entries).toHaveLength(1);
  rust.mockRestore();
  hydrated.mockRestore();
  useAccount.setState({ wallet: before });
});

test("a buy with SOL spends exactly what was typed, is booked in USD, and keeps SOL back", async () => {
  await source.walletCreate("test password 123", true).catch(() => {});
  const before = await source.walletBalances();
  const spend = (n: string) => source.spotQuote({ mint: FARTCOIN, side: "buy", size: { unit: "usd", value: n }, slippageBps: 50, money: "sol", spend: n });
  const quote = await spend("0.5");
  expect(quote.inAmount).toBe(0.5);
  expect(swapSide(quote)).toEqual({ side: "buy", mint: FARTCOIN });
  swap.mockRestore();
  const result = await source.spotSwap(quote.quoteId, useSettings.getState().spotFee, false);
  expect(result.avgPrice! * result.filledSize).toBeCloseTo(quote.inUsd);
  const after = await source.walletBalances();
  expect(after.usdc).toBe(before.usdc);
  expect(after.sol).toBeCloseTo(before.sol - 0.5);
  const all = await spend(String(after.sol));
  await expect(source.spotSwap(all.quoteId, useSettings.getState().spotFee, false)).rejects.toMatchObject({ kind: "rejected" });
  expect(spendableSol(1, extraLamports({ level: "auto", maxLamports: 2_000_000 }, null))).toBeCloseTo(0.988);
  expect(spendableSol(0.005, 0)).toBe(0);
});
