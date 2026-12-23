import { expect, test } from "bun:test";
import type { OwnMove, Transfer, VenueTransfers } from "@/gen";
import { explorerUrl, transferRows } from "./transfers";

const HOUR = 3_600_000;
const own = (m: Partial<OwnMove>): OwnMove => ({ id: "a", owner: "me", kind: "deposit", venue: "pacifica", asset: "USDC", amount: 50, to: null, at: 10 * HOUR, status: "done", tx: "sig", note: null, lastValid: null, ...m });
const listed = (t: Partial<Transfer>): VenueTransfers[] => [{ venue: "pacifica", from: 0, problem: null, transfers: [{ kind: "deposit", usd: 50, asset: "USDC", amount: 50, at: 10 * HOUR + 60_000, tx: null, ...t }] }];

test("a move in both lists is one line, with Desk's transaction", () => {
  const rows = transferRows(listed({}), [own({})]);
  expect(rows).toHaveLength(1);
  expect(rows[0]).toMatchObject({ status: "done", tx: "sig", usd: 50 });
  // the venue took its fee on top
  expect(transferRows(listed({ kind: "withdrawal", amount: -51, usd: -51 }), [own({ kind: "withdrawal", tx: null })])).toHaveLength(1);
});

test("other moves stay apart", () => {
  for (const other of [{ amount: 49 }, { at: 1 * HOUR }, { at: 20 * HOUR }, { status: "failed" as const }, { venue: "phoenix" as const }, { asset: "SOL" }]) expect(transferRows(listed({}), [own(other)])).toHaveLength(2);
  // both name a transaction: it decides
  expect(transferRows(listed({ tx: "other" }), [own({})])).toHaveLength(2);
  // two equal deposits, one booked so far
  expect(transferRows(listed({}), [own({}), own({ id: "b", at: 9 * HOUR })]).map((r) => r.status)).toEqual(["done", "waiting"]);
});

test("says what is known and no more", () => {
  const said = (m: Partial<OwnMove>) => transferRows([], [own(m)])[0]!;
  expect(said({ status: "sent" })).toMatchObject({ status: "waiting", said: "Not confirmed yet" });
  expect(said({ status: "failed" }).status).toBe("failed");
  expect(said({}).status).toBe("waiting");
  expect(said({ kind: "send", venue: null, to: "you" })).toMatchObject({ status: "done", amount: -50, to: "you" });
});

test("links", () => {
  expect(explorerUrl({ venue: "hyperliquid", tx: "0x1" })).toBe("https://app.hyperliquid.xyz/explorer/tx/0x1");
  expect(explorerUrl({ venue: null, tx: "s" })).toBe("https://solscan.io/tx/s");
  expect(explorerUrl({ venue: "pacifica", tx: null })).toBeNull();
});
