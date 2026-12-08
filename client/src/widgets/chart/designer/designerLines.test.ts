import { expect, test } from "bun:test";
import type { DesignerDraft } from "@/store/ui";
import { isLineClone } from "../useChartLines";
import { designerLines, designerSummary, levelOf } from "./designerLines";

const price = (n: number) => n.toFixed(2);
const draft: DesignerDraft = {
  ticketId: "t",
  marketId: "m",
  isLong: true,
  label: "Long 0.5 SOL",
  reason: null,
  levels: { entry: 196.2, tp: 198, sl: 195 },
  draggable: ["entry", "tp", "sl"],
  rungs: [],
};

test("lines: dotted, draggable as published, labels never match a real order line", () => {
  const lines = designerLines({ ...draft, draggable: ["tp"] }, price);
  expect(lines.map((l) => [l.id, l.label, l.draggable])).toEqual([
    ["designer:entry", "Draft · Long 196.20", false],
    ["designer:tp", "Draft · TP 198.00", true],
    ["designer:sl", "Draft · SL 195.00", false],
  ]);
  expect(lines.every((l) => l.lineStyle === "dotted")).toBe(true);
  expect(isLineClone({ type: "hline", text: { value: "TP 198.00" } }, lines.map((l) => l.label))).toBe(false);
});

test("rungs: locked, drawn under the levels, never a level", () => {
  const lines = designerLines({ ...draft, levels: { from: 190, to: 188 }, rungs: [190, 189, 188] }, price);
  expect(lines.slice(0, 3).every((l) => !l.draggable)).toBe(true);
  expect(lines.map((l) => levelOf(l.id))).toEqual([null, null, null, "from", "to"]);
  expect(levelOf("order:x")).toBeNull();
});

test("summary", () => {
  expect(designerSummary(draft, price)).toBe("Long 0.5 SOL @ 196.20 · TP 198.00 · SL 195.00");
  expect(designerSummary({ ...draft, label: "Scale Long 1 SOL", levels: { from: 190, to: 188 } }, price)).toBe("Scale Long 1 SOL · 190.00 → 188.00");
});
