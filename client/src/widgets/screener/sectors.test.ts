import { expect, test } from "bun:test";
import type { Row } from "./rows";
import { bySector } from "./sectors";

const row = (symbol: string, volume24h: number, change24h: number) => ({ market: { id: symbol, symbol }, ticker: { volume24h, change24h } }) as Row;

test("groups by sector, unknown coins under Other, change weighted by volume", () => {
  const s = bySector([row("BTC", 300, 0.04), row("ETH", 100, 0), row("kPEPE", 10, -0.1), row("NEWCOIN", 5, 0.2), row("SOL", 0, 0.5)]);
  expect(s.map((g) => [g.name, g.rows.length])).toEqual([["Majors", 2], ["Memes", 1], ["Other", 1]]);
  expect(s[0].change).toBeCloseTo(0.03);
});
