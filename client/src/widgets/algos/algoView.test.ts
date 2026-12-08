import { expect, test } from "bun:test";
import type { AlgoState, AlgoStatus } from "@/gen";
import { algoProgress, sortAlgos } from "./algoView";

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
