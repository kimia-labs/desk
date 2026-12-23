import type { SpotOrderKind } from "@/gen";
import type { OrderSide, SecurityMode } from "@/model";

export type SpotOrderType = "market" | "limit" | "stop";

export const typesFor = (side: OrderSide): { value: SpotOrderType; label: string }[] => [
  { value: "market", label: "Market" },
  { value: "limit", label: side === "buy" ? "Buy below" : "Sell above" },
  ...(side === "sell" ? [{ value: "stop" as const, label: "Stop-loss" }] : []),
];

export const kindOf = (side: OrderSide, type: SpotOrderType): SpotOrderKind => (side === "buy" ? "buy_below" : type === "stop" ? "stop_loss" : "sell_above");

/** What a resting order can't do with these security settings; null = nothing special. */
export function orderLimits(mode: SecurityMode): { text: string; isBlocked: boolean } | null {
  if (mode.mode === "every_trade") return { text: "Desk is set to ask on every trade, so it can't act by itself. Change it in Settings, Trading.", isBlocked: true };
  if (mode.minutes !== null) return { text: `Desk locks after ${mode.minutes} min without use, and a locked Desk can't trade. To keep orders working, pick Lock when I quit in Settings, Trading.`, isBlocked: false };
  return null;
}
