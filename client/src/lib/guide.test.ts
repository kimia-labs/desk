import { expect, test } from "bun:test";
import type { OrderLogEntry } from "@/gen";
import type { Position, VenueAccount, WalletStatus } from "@/model";
import { guideSteps, type GuideFacts } from "./guide";

const wallet = (kind: WalletStatus["kind"], needsBackup = false): WalletStatus => ({ kind, pubkey: "me", wallets: [{ id: "main", name: "W", pubkey: "me", kind, active: true, needsBackup }], storage: "file", passwordSet: true, touchId: false });
const none: WalletStatus = { kind: "none", wallets: [], storage: "file", passwordSet: false, touchId: false };
const venue = (v: Partial<VenueAccount>): VenueAccount => ({ venue: "phoenix", status: "ok", equityUsd: 0, uPnl: 0, positions: [], openOrders: [], ...v });
const facts = (f: Partial<GuideFacts>): GuideFacts => ({ wallet: wallet("key"), balances: null, venues: [], fills: 0, log: [], ...f });
const done = (f: Partial<GuideFacts>) => guideSteps(facts(f)).filter((s) => s.isDone).map((s) => s.id);
const line = (e: Partial<OrderLogEntry>) => ({ wallet: "me", outcome: "accepted", action: "place", what: "buy 1 at market", ...e }) as OrderLogEntry;

test("nothing is done without a wallet that can sign", () => {
  const rich = { balances: { sol: 1, usdc: 100 }, venues: [venue({ collateralUsd: 5 })], fills: 3 };
  expect(done({ wallet: none, ...rich })).toEqual([]);
  expect(done({ wallet: wallet("watch_only"), ...rich })).toEqual([]);
});

test("each step follows the real state", () => {
  expect(done({ wallet: wallet("key", true) })).toEqual(["wallet"]);
  expect(done({})).toEqual(["wallet", "backup"]);
  expect(done({ balances: { sol: 1, usdc: 0 } })).not.toContain("fund");
  expect(done({ balances: { sol: 0.05, usdc: 20 } })).toEqual(["wallet", "backup", "fund"]);
  // money at the venue was in the wallet once
  expect(done({ venues: [venue({ collateralUsd: 20 })] })).toEqual(["wallet", "backup", "fund", "deposit"]);
  expect(done({ venues: [venue({ venue: "jupiter_predict", equityUsd: 20 })] })).not.toContain("deposit");
});

test("only an accepted order of this wallet counts, and only a stop-loss is a stop", () => {
  expect(done({ log: [line({})] })).toContain("order");
  for (const other of [{ outcome: "refused" as const }, { wallet: "other" }, { action: "cancel" as const }]) expect(done({ log: [line(other)] })).not.toContain("order");
  expect(done({ log: [line({ action: "set_stops", what: "long: take-profit 200" })] })).not.toContain("stop");
  expect(done({ log: [line({ action: "set_stops", what: "long: stop-loss 90" })] })).toContain("stop");
  const position = { stopLoss: 90 } as Position;
  expect(done({ venues: [venue({ positions: [position] })] })).toEqual(["wallet", "backup", "order", "stop"]);
});
