import { coinOf } from "@/lib/netExposure";
import type { Market } from "@/model";
import type { AdvancedDraft } from "./orderTypes";
import type { LegDraft, TpslDraft } from "./TpslSection";

export type TypedInputs = { sizeInput: string; unit: "base" | "usd"; draft: AdvancedDraft; tpsl: TpslDraft };

export function isSameCoin(a: Market, b: Market) {
  if (a.kind !== "perp" || b.kind !== "perp") return a.id === b.id;
  const [x, y] = [coinOf(a), coinOf(b)];
  return x.coin === y.coin && x.units === y.units;
}

/** A leg in % follows the new entry; one typed as a price belongs to the old coin. */
const withoutPrices = (leg: LegDraft): LegDraft => ({ ...leg, trigger: leg.mode === "pct" ? leg.trigger : "", limit: "" });

/**
 * What stays typed when the ticket moves to another market. The same coin on another venue keeps
 * everything; another coin keeps only what means the same there: a USD size and % exits. 10 SOL must not turn into 10 BTC.
 */
export function carryOver(from: Market, to: Market, typed: TypedInputs): TypedInputs {
  if (isSameCoin(from, to)) return typed;
  return {
    unit: typed.unit,
    sizeInput: typed.unit === "usd" ? typed.sizeInput : "",
    draft: { ...typed.draft, trigger: "", stopLimit: "", priceA: "", priceB: "" },
    tpsl: { ...typed.tpsl, tp: withoutPrices(typed.tpsl.tp), sl: withoutPrices(typed.tpsl.sl) },
  };
}
