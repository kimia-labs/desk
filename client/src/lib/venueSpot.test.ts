import { expect, test } from "bun:test";
import type { Market } from "@/model";
import { coinLogoUrls } from "./coinLogos";
import { iconOf, isToken, isVenueSpot, pairOf } from "./venueSpot";

const hype: Market = { id: "hyperliquid:@107", venue: "hyperliquid", kind: "spot", symbol: "@107", name: "HYPE/USDC", decimals: 3, tick: 0.001, isolatedOnly: false };

test("a venue's spot coin is no Solana token and no perp", () => {
  expect([isVenueSpot(hype), isToken(hype)]).toEqual([true, false]);
  const token = { ...hype, id: "solana:x", venue: "solana" as const };
  expect([isVenueSpot(token), isToken(token)]).toEqual([false, true]);
  expect(isVenueSpot({ ...hype, kind: "perp" })).toBe(false);
  expect(pairOf(hype)).toEqual({ base: "HYPE", quote: "USDC" });
});

test("a spot coin that calls itself BTC gets no BTC logo", () => {
  const { symbol, src } = iconOf({ ...hype, name: "BTC/USDC" });
  expect(symbol).toBe("BTC");
  expect(coinLogoUrls(symbol, src)).toEqual([]);
});

test("Hyperliquid's own and Unit's coins get theirs, on Hyperliquid only", () => {
  expect(iconOf({ ...hype }).src).toContain("/HYPE.svg");
  expect(iconOf({ ...hype, name: "UBTC/USDC" }).src).toContain("/BTC.svg");
  expect(iconOf({ ...hype, venue: "phoenix" }).src).toBe("");
});
