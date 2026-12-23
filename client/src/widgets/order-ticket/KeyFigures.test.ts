import { expect, test } from "bun:test";
import { splitKeyRows } from "./KeyFigures";

test("liquidation, fee and margin are pinned, for one venue and for a routed order", () => {
  const own: [string, string][] = [["Est. entry", "1"], ["Order value", "2"], ["Est. liq.", "3"], ["Fee", "4"], ["Margin req.", "5"]];
  expect(splitKeyRows(own).key.map(([k]) => k)).toEqual(["Est. liq.", "Fee", "Margin req."]);
  expect(splitKeyRows(own).rest.map(([k]) => k)).toEqual(["Est. entry", "Order value"]);
  const routed: [string, string][] = [["Phoenix", "1"], ["Est. liq. Phoenix", "3"], ["Fees", "4"], ["Funding, 8h", "0"], ["Margin req.", "5"]];
  expect(splitKeyRows(routed).key.map(([k]) => k)).toEqual(["Est. liq. Phoenix", "Fees", "Margin req."]);
});
