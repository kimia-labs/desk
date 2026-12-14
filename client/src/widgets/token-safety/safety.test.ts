import { expect, test } from "bun:test";
import type { TokenSafety } from "@/model";
import { checks, counts } from "./safety";

const base: TokenSafety = {
  mint: "m",
  mintAuthority: "no",
  freezeAuthority: "no",
  honeypot: "no",
  devSold: "no",
  top10Pct: 20,
  top10Basis: "ex_pools",
  devHoldingPct: 1,
  gtScore: 80,
  tokenAgeSecs: 400 * 86_400,
  liquidityUsd: 1_000_000,
  checkedAt: 0,
};

const level = (s: TokenSafety, label: string) => checks(s).find((c) => c.label.startsWith(label))?.level;

test("clean token has no red or warn", () => {
  expect(counts(checks(base))).toEqual({ red: 0, warn: 0 });
});

test("authorities and honeypot go red; dev sold warns", () => {
  const s: TokenSafety = { ...base, mintAuthority: "yes", freezeAuthority: "yes", honeypot: "yes", devSold: "yes" };
  expect(counts(checks(s))).toEqual({ red: 3, warn: 1 });
});

test("top 10 ex pools: red over 50, warn over 30", () => {
  expect(level({ ...base, top10Pct: 51 }, "Top 10")).toBe("red");
  expect(level({ ...base, top10Pct: 31 }, "Top 10")).toBe("warn");
  expect(level({ ...base, top10Pct: 30 }, "Top 10")).toBe("ok");
});

test("top 10 incl pools only warns over 50 and says so", () => {
  const s: TokenSafety = { ...base, top10Basis: "incl_pools", top10Pct: 60 };
  const c = checks(s).find((c) => c.label.startsWith("Top 10"))!;
  expect([c.label, c.level]).toEqual(["Top 10 holders (incl. pools)", "warn"]);
  expect(level({ ...s, top10Pct: 40 }, "Top 10")).toBe("ok");
});

test("thresholds warn: dev holding, age, liquidity, gt score", () => {
  const s: TokenSafety = { ...base, devHoldingPct: 6, tokenAgeSecs: 3_600, liquidityUsd: 49_000, gtScore: 29 };
  expect(counts(checks(s))).toEqual({ red: 0, warn: 4 });
});

test("missing data is unknown, never a pass", () => {
  const s: TokenSafety = { mint: "m", mintAuthority: "unknown", freezeAuthority: "unknown", honeypot: "unknown", devSold: "unknown", top10Basis: "unknown", top10Pct: 10, checkedAt: 0 };
  expect(checks(s).every((c) => c.level === "unknown" && c.value === "unknown")).toBe(true);
});
