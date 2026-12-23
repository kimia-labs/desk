import { formatNumber, formatUsd } from "@/lib/format";
import { riskSize } from "@/lib/trading";

export type RiskUnit = "usd" | "pct";
export type RiskDraft = { input: string; unit: RiskUnit };

const MAX_RISK_PCT = 100;

export type RiskResult = { size: number; riskUsd: number; problem: null } | { size: 0; riskUsd: number; problem: string };

/** The whole lots that lose at most the typed risk when the stop fills, both fees included; or why there is no size yet. */
export function sizeByRisk(p: { draft: RiskDraft; equityUsd?: number; entry: number; stop?: number; lot: number; feeRate: number; symbol: string }): RiskResult {
  const typed = Number(p.draft.input) || 0;
  const none = (problem: string, riskUsd = 0): RiskResult => ({ size: 0, riskUsd, problem });
  if (!(typed > 0)) return none("Enter what you risk");
  if (p.draft.unit === "pct" && typed > MAX_RISK_PCT) return none(`Risk must be at most ${MAX_RISK_PCT}%`);
  if (p.draft.unit === "pct" && !(p.equityUsd && p.equityUsd > 0)) return none("The account balance isn't known. Enter the risk in $");
  const riskUsd = p.draft.unit === "usd" ? typed : (p.equityUsd! * typed) / 100;
  if (!p.stop) return none("Enter a stop price", riskUsd);
  if (!(p.entry > 0)) return none("Waiting for a price", riskUsd);
  if (p.stop === p.entry) return none("The stop is at the entry price", riskUsd);
  const size = riskSize({ entry: p.entry, stop: p.stop, riskUsd, lot: p.lot, feeRate: p.feeRate });
  return size === null ? none(`${formatUsd(riskUsd)} is too little for the smallest size, ${p.lot} ${p.symbol}`, riskUsd) : { size, riskUsd, problem: null };
}

/** Said beside the size when the account can't carry it. */
export function marginNote(cost: number, available: number | undefined, leverage: number): string | null {
  if (available === undefined || cost <= available) return null;
  return `Needs ${formatUsd(cost)} margin at ${formatNumber(leverage, 0)}x, ${formatUsd(available)} available. Risk less or raise the leverage`;
}
