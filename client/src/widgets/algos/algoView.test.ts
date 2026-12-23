import { expect, test } from "bun:test";
import type { AlgoState, AlgoStatus } from "@/gen";
import type { Desk, Position } from "@/model";
import { algoProgress, endedText, sortAlgos, stopGuard, unlockLines } from "./algoView";

const algo = (id: string, status: AlgoStatus, updatedAt: number, filled = "0", size = "2"): AlgoState => ({
  id,
  spec: { venue: "pacifica", symbol: "SOL", side: "buy", size, reduceOnly: false, kind: { type: "swarm", lots: 2, irregular: false } },
  status,
  filled,
  childOrders: 0,
  slicesDone: 0,
  startedAt: 0,
  updatedAt,
});

test("algoProgress: filled share of size, capped", () => {
  expect(algoProgress(algo("a", "running", 0, "0.5"))).toBe(25);
  expect(algoProgress(algo("a", "done", 0, "3"))).toBe(100);
  expect(algoProgress(algo("a", "running", 0, "1", "0"))).toBe(0);
});

test("sortAlgos: active first, then newest change", () => {
  const list = [algo("done-new", "done", 9), algo("run-old", "running", 1), algo("paused-new", "paused", 5)];
  expect(sortAlgos(list).map((a) => a.id)).toEqual(["paused-new", "run-old", "done-new"]);
});

const trail: AlgoState = { ...algo("t", "running", 0), spec: { venue: "pacifica", symbol: "SOL", side: "sell", size: "1", reduceOnly: true, kind: { type: "trail", distanceBps: 100 } } };
const deskWith = (p: Partial<Position>[], status: "ok" | "disconnected" = "ok") =>
  ({ totalEquityUsd: 0, uPnl: 0, venues: [{ venue: "pacifica", status, equityUsd: 0, uPnl: 0, openOrders: [], positions: p }] }) as unknown as Desk;

test("stopGuard: says what the venue holds, never guesses", () => {
  const long = { symbol: "SOL", side: "long" } as const;
  expect(stopGuard(trail, deskWith([{ ...long, stopLoss: 99 }]))).toEqual({ text: "Stop-loss 99 on Pacifica protects your SOL long", isSafe: true });
  expect(stopGuard(trail, deskWith([long]))).toEqual({ text: "No stop-loss on your SOL long", isSafe: false });
  expect(stopGuard(trail, deskWith([{ symbol: "SOL", side: "short", stopLoss: 99 }]))?.text).toBe("Position closed");
  expect(stopGuard(trail, null)?.isSafe).toBe(false);
  expect(stopGuard(trail, deskWith([], "disconnected"))?.isSafe).toBe(false);
  expect(stopGuard(algo("a", "paused", 0), deskWith([]))).toBeNull();
});

test("unlockLines: status and protection of each algo", () => {
  const desk = deskWith([{ symbol: "SOL", side: "long", stopLoss: 99 }]);
  expect(unlockLines([trail, { ...algo("b", "failed", 0), message: "no fee" }], desk)).toEqual([
    "Trailing stop 1% SOL long waited while locked, runs again. Stop-loss 99 on Pacifica protects your SOL long",
    "Swarm Buy 2 SOL stopped: no fee. Stop-loss 99 on Pacifica protects your SOL long",
  ]);
});

test("endedText: an algo that stopped or paused by itself is told, a user's own pause is not", () => {
  const ended = (status: AlgoStatus, message?: string) => endedText({ ...algo("a", status, 0), message }, "running");
  expect(ended("failed", "no margin")).toContain("stopped: no margin");
  expect(ended("paused", "venue busy")).toContain("paused: venue busy");
  expect(ended("paused")).toBeNull();
  expect(endedText({ ...algo("a", "paused", 0), message: "old" }, undefined)).toBeNull();
});
