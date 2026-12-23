import { expect, test } from "bun:test";
import type { WalletTrade } from "@/model";
import { devSells, tradesOf } from "./trades";

const MINT = "Mint";
const trade = (tx: string, kind: "buy" | "sell", at: number, fromMint = kind === "sell" ? MINT : "SOL"): WalletTrade => ({
  tx,
  pool: "p",
  dex: "raydium",
  kind,
  fromMint,
  toMint: fromMint === MINT ? "SOL" : MINT,
  fromAmount: 1,
  toAmount: 1,
  usd: 10,
  at,
  anomalous: false,
});

test("dev sells: only sells of the mint, after since, not yet seen", () => {
  const rows = [trade("a", "sell", 100), trade("b", "buy", 100), trade("c", "sell", 10), trade("d", "sell", 100, "OTHER"), trade("e", "sell", 200)];
  expect(devSells(rows, MINT, 50, new Set(["e"])).map((t) => t.tx)).toEqual(["a"]);
});

test("tradesOf keeps the mint's trades, newest first", () => {
  const rows = [trade("a", "buy", 1), { ...trade("b", "sell", 3), fromMint: "X", toMint: "Y" }, trade("c", "sell", 2)];
  expect(tradesOf([rows], MINT).map((t) => t.tx)).toEqual(["c", "a"]);
});
