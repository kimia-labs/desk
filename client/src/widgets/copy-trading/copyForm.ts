import type { CopyConfig, CopySource, CopyState, PriorityFee } from "@/gen";
import type { SecurityMode } from "@/model";

/** What is typed; numbers stay text until they are saved. Rust checks every limit again. */
export type CopyDraft = {
  source: CopySource;
  address: string;
  name: string;
  sizeType: "fixed" | "percent";
  size: string;
  maxTrade: string;
  maxDay: string;
  maxOpen: string;
  maxDrift: string;
  /** percent */
  slippage: string;
  /** percent, perps only; empty = no stop-loss */
  stopLoss: string;
  copyExits: boolean;
  /** comma or space between entries */
  blocklist: string;
};

export const EMPTY_DRAFT: CopyDraft = {
  source: "solana",
  address: "",
  name: "",
  sizeType: "fixed",
  size: "25",
  maxTrade: "50",
  maxDay: "100",
  maxOpen: "200",
  maxDrift: "2",
  slippage: "1",
  stopLoss: "5",
  copyExits: true,
  blocklist: "",
};

const ADDRESS: Record<CopySource, RegExp> = {
  solana: /^[1-9A-HJ-NP-Za-km-z]{32,44}$/,
  hyperliquid: /^0x[0-9a-fA-F]{40}$/,
};

/** The config to save, or what is wrong with the draft. */
export function toConfig(d: CopyDraft, fee: PriorityFee): CopyConfig | string {
  const address = d.address.trim();
  if (!ADDRESS[d.source].test(address)) return d.source === "solana" ? "Enter a Solana wallet address" : "Enter a Hyperliquid address (0x…)";
  const [size, maxTradeUsd, maxDayUsd, maxOpenUsd, maxDriftPct, slippage] = [d.size, d.maxTrade, d.maxDay, d.maxOpen, d.maxDrift, d.slippage].map(Number);
  if (![size, maxTradeUsd, maxDayUsd, maxOpenUsd, maxDriftPct, slippage].every((n) => Number.isFinite(n) && n > 0)) return "Every number has to be above 0";
  if (d.sizeType === "percent" && size > 100) return "Copy at most 100% of their size";
  if (maxTradeUsd > maxDayUsd || maxTradeUsd > maxOpenUsd) return "The most per trade can't be over the most per day or the most open";
  if (maxDriftPct > 20) return "The price difference can be at most 20%";
  if (slippage > 5) return "Slippage can be at most 5%";
  const stopLossPct = d.source === "solana" || d.stopLoss === "" ? null : Number(d.stopLoss);
  if (stopLossPct !== null && !(stopLossPct > 0 && stopLossPct <= 50)) return "The stop-loss must be above 0 and at most 50%, or empty for none";
  return {
    source: d.source,
    address,
    name: d.name.trim() || `${address.slice(0, 4)}…${address.slice(-4)}`,
    size: { type: d.sizeType, value: size },
    maxTradeUsd,
    maxDayUsd,
    maxOpenUsd,
    maxDriftPct,
    slippageBps: Math.max(1, Math.round(slippage * 100)),
    stopLossPct,
    copyExits: d.copyExits,
    blocklist: d.blocklist.split(/[\s,]+/).filter(Boolean),
    fee,
  };
}

export const toDraft = (c: CopyConfig): CopyDraft => ({
  source: c.source,
  address: c.address,
  name: c.name,
  sizeType: c.size.type,
  size: String(c.size.value),
  maxTrade: String(c.maxTradeUsd),
  maxDay: String(c.maxDayUsd),
  maxOpen: String(c.maxOpenUsd),
  maxDrift: String(c.maxDriftPct),
  slippage: String(c.slippageBps / 100),
  stopLoss: c.stopLossPct === null ? "" : String(c.stopLossPct),
  copyExits: c.copyExits,
  blocklist: c.blocklist.join(", "),
});

/** What protects copied trades, in words. */
export function stopText(c: Pick<CopyConfig, "source" | "stopLossPct">): string {
  if (c.source === "solana") return "Copied swaps have no stop-loss.";
  if (c.stopLossPct === null) return "Copied positions get no stop-loss.";
  return `Each copied position gets a stop-loss ${c.stopLossPct}% from its average entry. In a fast market it can fill at a worse price.`;
}

/** When copying stands still with these security settings. */
export function copyLimits(mode: SecurityMode): string {
  if (mode.mode === "every_trade") return "Desk is set to ask on every trade, so it can't copy by itself. Change it in Settings, Trading.";
  const lock = mode.minutes === null ? "" : ` Desk locks after ${mode.minutes} min without use; to keep copying, pick Lock when I quit in Settings, Trading.`;
  return `Copies only while Desk is open and unlocked. Trades they make in between are missed for good.${lock}`;
}

export const nameOf = (state: CopyState, followId: string) => state.follows.find((f) => f.id === followId)?.config.name ?? "";
