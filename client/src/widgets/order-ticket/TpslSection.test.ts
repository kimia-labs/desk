import { expect, test } from "bun:test";
import { validateTpsl } from "@/lib/trading";
import { EMPTY_TPSL, resolveLegs, type LegDraft } from "./TpslSection";

const errors = (sl: Partial<LegDraft>, tp: Partial<LegDraft> = {}) => {
  const draft = { open: true, sl: { ...EMPTY_TPSL.sl, ...sl }, tp: { ...EMPTY_TPSL.tp, ...tp } };
  return validateTpsl({ entry: 100, side: "long", ...resolveLegs(draft, 100, "long") });
};

test("a limit typed without its trigger blocks the order: it must not go out without the exit", () => {
  expect(errors({ limit: "94" })).toEqual({ stopLoss: "Stop loss needs a trigger price" });
  expect(errors({ mode: "pct", limit: "94" })).toEqual({ stopLoss: "Stop loss needs a trigger price" });
  expect(errors({}, { limit: "120" })).toEqual({ takeProfit: "Take profit needs a trigger price" });
  expect(errors({ trigger: "95", limit: "94" })).toEqual({});
  expect(errors({})).toEqual({});
});
