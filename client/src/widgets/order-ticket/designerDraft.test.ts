import { expect, test } from "bun:test";
import { designerIsLong, designerShape, moveDesigned, placeDesigned, sideLadderEnds, type DesignerInputs } from "./designerDraft";
import { DEFAULT_DRAFT, type TicketType } from "./orderTypes";
import { EMPTY_TPSL } from "./TpslSection";

const ctx = { last: 100, touch: 100, decimals: 2 };
const inputs = (type: TicketType, patch: Partial<DesignerInputs> = {}): DesignerInputs => ({ type, isLong: true, limit: "", draft: DEFAULT_DRAFT, tpsl: EMPTY_TPSL, ...patch });

test("side: resting orders buy below the market, stops buy above it (breakout)", () => {
  expect(designerIsLong("limit", 99, 100)).toBe(true);
  expect(designerIsLong("limit", 101, 100)).toBe(false);
  expect(designerIsLong("scale", 99, 100)).toBe(true);
  expect(designerIsLong("stop_market", 101, 100)).toBe(true);
  expect(designerIsLong("stop_limit", 99, 100)).toBe(false);
});

test("place limit above market: short, entry there, default TP 1% below and SL 0.5% above", () => {
  const next = placeDesigned(inputs("limit"), 110, ctx);
  expect(next.isLong).toBe(false);
  expect(next.limit).toBe("110");
  expect(next.tpsl).toEqual({ open: true, tp: { mode: "price", trigger: "108.9", limit: "" }, sl: { mode: "price", trigger: "110.55", limit: "" } });
});

test("place market: legs in % so they follow the moving entry", () => {
  const next = placeDesigned(inputs("market"), 90, ctx);
  expect(next.isLong).toBe(true);
  expect(next.tpsl.tp).toEqual({ mode: "pct", trigger: "1", limit: "" });
  expect(next.tpsl.sl).toEqual({ mode: "pct", trigger: "0.5", limit: "" });
});

test("place keeps a TP typed in %, it follows the entry", () => {
  const tp = { mode: "pct" as const, trigger: "3", limit: "" };
  expect(placeDesigned(inputs("limit", { tpsl: { ...EMPTY_TPSL, tp } }), 90, ctx).tpsl.tp).toBe(tp);
});

test("place stop / scale / scale side", () => {
  expect(placeDesigned(inputs("stop_limit"), 105, ctx).draft).toMatchObject({ trigger: "105", stopLimit: "105" });
  const scale = placeDesigned(inputs("scale"), 90, ctx);
  expect(scale.draft).toMatchObject({ priceA: "90", priceB: "89.1" });
  expect(scale.tpsl).toBe(EMPTY_TPSL);
  expect(placeDesigned(inputs("scale_side"), 98, ctx).draft.offsetPct).toBe("2");
});

test("move: entry across the market flips and starts over; levels write their field", () => {
  const long = placeDesigned(inputs("limit"), 95, ctx);
  expect(moveDesigned(long, "entry", 96, ctx).limit).toBe("96");
  const flipped = moveDesigned(long, "entry", 105, ctx);
  expect(flipped.isLong).toBe(false);
  expect(flipped.tpsl.sl.trigger).toBe("105.52");
  expect(moveDesigned(long, "tp", 97, ctx).tpsl.tp).toEqual({ mode: "price", trigger: "97", limit: "" });
  expect(moveDesigned(inputs("scale"), "to", 80, ctx).draft.priceB).toBe("80");
});

test("move a Scale Side end: the other end stays put", () => {
  const side = inputs("scale_side", { draft: { ...DEFAULT_DRAFT, offsetPct: "1", rangePct: "2" } });
  const next = moveDesigned(side, "from", 98, ctx);
  expect(next.draft).toMatchObject({ offsetPct: "2", rangePct: "1" });
  expect(sideLadderEnds(100, next.draft, true).to).toBeCloseTo(97);
});

test("shape: levels per type; market entry is locked; empty prices dropped", () => {
  const base = { isLong: true, limitPrice: 0, draft: DEFAULT_DRAFT, legs: {}, entry: 100, touch: 100 };
  expect(designerShape({ ...base, type: "market", legs: { takeProfit: { trigger: 101 } } })).toEqual({ levels: { entry: 100, tp: 101 }, draggable: ["tp"] });
  expect(designerShape({ ...base, type: "limit", limitPrice: 0 })).toEqual({ levels: {}, draggable: [] });
  expect(designerShape({ ...base, type: "scale", draft: { ...DEFAULT_DRAFT, priceA: "90", priceB: "89" } }).levels).toEqual({ from: 90, to: 89 });
  const side = designerShape({ ...base, type: "scale_side", isLong: false });
  expect(side.levels.from).toBeCloseTo(100.25);
  expect(side.levels.to).toBeCloseTo(101.25);
});
