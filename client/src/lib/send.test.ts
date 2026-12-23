import { expect, test } from "bun:test";
import { SOL, USDC_MINT, askText, inGroups, sendAssets, stepAfterSend } from "./send";

const YOU = "AJooF3xRkSx1PUC5Y9dNZHy9LMHcx5xKhPxj4iW4jepf";

test("the user is always shown the whole address", () => {
  expect(inGroups(YOU).join("")).toBe(YOU);
  expect(askText({ id: "1", to: YOU, mint: null, amount: "1.5", networkFeeSol: 0, accountCostSol: 0, warnings: [] })).toBe(`Send 1.5 SOL to ${YOU}`);
});

test("only a send that surely didn't happen can be tried again", () => {
  expect(stepAfterSend({ kind: "unknown", message: "x" }).step).toBe("unknown");
  expect(stepAfterSend({ kind: "rejected", message: "no" })).toEqual({ step: "failed", message: "no" });
});

test("each asset once", () => {
  expect(sendAssets([{ mint: USDC_MINT, amount: 1, usd: 1 }, { mint: YOU, amount: 1, usd: null }])).toEqual([SOL, USDC_MINT, YOU]);
  expect(sendAssets(null)).toEqual([SOL, USDC_MINT]);
});
