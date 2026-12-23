import type { LaunchEvent, Position, Ticker, Trade } from "@/model";
import { formatNumber, formatPct, formatUsd } from "@/lib/format";
import type { ArbRow } from "@/lib/pairs";
import { liqDistance } from "@/widgets/positions/positionMath";

export type AlertKind = "price" | "funding" | "whale" | "launch" | "liquidation";

export type AlertRule = { id: string } & (
  | { kind: "price"; marketId: string; label: string; above: boolean; px: number }
  /** fraction: 0.5 = 50% spread APR */
  | { kind: "funding"; minApr: number }
  | { kind: "whale"; marketId: string; label: string; minUsd: number }
  | { kind: "launch"; graduatedOnly: boolean }
  /** fraction of mark */
  | { kind: "liquidation"; distance: number }
);

/** `since`: unix ms; older trades and launches (backlog on subscribe) never fire. */
export type Snapshot = { since: number; tickers: Record<string, Ticker>; arb: ArbRow[]; trades: Record<string, Trade[]>; launches: LaunchEvent[]; positions: Position[] };

export const DEDUPE_MS = 60_000;

/** Alert text by key; null = its data hasn't loaded, so true or false isn't known yet. */
export type Conditions = Map<string, string | null>;

/** Conditions true (or unknown) now; keys name the condition, not the rule, so twin rules dedupe. */
export function active(rule: AlertRule, s: Snapshot): Conditions {
  const on: Conditions = new Map();
  switch (rule.kind) {
    case "price": {
      const px = s.tickers[rule.marketId]?.last;
      const key = `price:${rule.marketId}:${rule.above ? "above" : "below"}:${rule.px}`;
      if (px === undefined) on.set(key, null);
      else if (rule.above ? px >= rule.px : px <= rule.px) on.set(key, `${rule.label} ${rule.above ? "above" : "below"} ${rule.px.toLocaleString("en-US", { maximumFractionDigits: 8 })}`);
      break;
    }
    case "funding":
      for (const r of s.arb)
        if (!r.quote) on.set(`funding:${r.coin}:${rule.minApr}`, null);
        else if (Math.abs(r.quote.spreadApr) >= rule.minApr) on.set(`funding:${r.coin}:${rule.minApr}`, `${r.coin} funding spread ${formatPct(r.quote.spreadApr)} APR`);
      break;
    case "whale":
      for (const t of s.trades[rule.marketId] ?? []) {
        const usd = t.usd ?? t.price * t.size;
        if (t.time >= s.since && usd >= rule.minUsd) on.set(`whale:${rule.marketId}:${t.time}:${t.side}:${usd}`, `${rule.label} whale ${t.side} ${formatUsd(usd, 0)}`);
      }
      break;
    case "launch":
      for (const l of s.launches)
        if (l.at * 1000 >= s.since && (!rule.graduatedOnly || l.kind === "launchpad_graduated"))
          on.set(`launch:${l.mint}:${l.kind}`, `${l.symbol ?? l.mint.slice(0, 6)} ${l.kind === "launchpad_graduated" ? "graduated" : "launched"}${l.dex ? ` on ${l.dex}` : ""}`);
      break;
    case "liquidation":
      for (const p of s.positions) {
        const d = p.kind === "perp" ? liqDistance(p) : null;
        if (d !== null && d <= rule.distance) on.set(`liquidation:${p.venue}:${p.symbol}:${p.side}`, `${p.symbol} ${p.side} is ${formatNumber(d * 100, 1)}% from liquidation`);
      }
      break;
  }
  return on;
}

/** Conditions that turned true between two snapshots: crosses and new events, not data loading in. */
export function fired(before: Conditions, now: Conditions): Map<string, string> {
  return new Map([...now].filter((e): e is [string, string] => e[1] !== null && !before.has(e[0])));
}

export function suppressed(history: readonly { key: string; at: number }[], key: string, at: number): boolean {
  return history.some((h) => h.key === key && at - h.at < DEDUPE_MS);
}
