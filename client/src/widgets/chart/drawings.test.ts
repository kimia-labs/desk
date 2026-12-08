import { expect, test } from "bun:test";
import type { SerializedDrawing } from "@luxalgo/vela";
import { restoredDrawings, userDrawings } from "./drawings";

const drawing = (id: string, type = "trendline"): SerializedDrawing => ({
  id,
  type,
  paneId: "main",
  anchors: [{ time: 1, price: 100 }],
  style: {},
  locked: false,
  visible: true,
  zIndex: 1,
  createdAt: 1,
});

test("host drawings are never saved as user drawings", () => {
  const all = [drawing("dw-1", "hline"), drawing("dw-2"), drawing("user-0")];
  expect(userDrawings(all, new Set(["dw-1"])).map((d) => d.id)).toEqual(["dw-2", "user-0"]);
});

test("restore keeps host drawings, drops the old symbol's and re-ids the saved set", () => {
  const all = [drawing("dw-1", "hline"), drawing("dw-2")];
  const saved = [drawing("dw-1", "box"), drawing("user-0", "fibretracement")];
  const out = restoredDrawings(all, new Set(["dw-1"]), saved);
  expect(out.map((d) => [d.id, d.type])).toEqual([
    ["dw-1", "hline"],
    ["user-0", "box"],
    ["user-1", "fibretracement"],
  ]);
});
