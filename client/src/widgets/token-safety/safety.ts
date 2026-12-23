import type { Flag, TokenSafety } from "@/model";
import { formatCompactUsd, formatNumber } from "@/lib/format";

/** `unknown` is never a pass. */
export type Level = "red" | "warn" | "ok" | "unknown";
export type Check = { label: string; value: string; level: Level; source: string };

const DAY_SECS = 86_400;

const INFO = "CoinGecko token info";
const flagValue = (f: Flag, yes: string, no: string) => (f === "yes" ? yes : f === "no" ? no : "unknown");
const flagLevel = (f: Flag, yes: Level): Level => (f === "yes" ? yes : f === "no" ? "ok" : "unknown");

/** `bad(v)` picks the level for a known value. */
function num(label: string, v: number | undefined, show: (v: number) => string, bad: (v: number) => Level, source: string): Check {
  return v === undefined ? { label, value: "unknown", level: "unknown", source } : { label, value: show(v), level: bad(v), source };
}

const pct = (v: number) => `${formatNumber(v, 1)}%`;

function top10(s: TokenSafety): Check {
  if (s.top10Basis === "incl_pools")
    return num("Top 10 holders (incl. pools)", s.top10Pct, pct, (v) => (v > 50 ? "warn" : "ok"), INFO);
  const top = s.top10Basis === "ex_pools" ? s.top10Pct : undefined;
  return num("Top 10 holders", top, pct, (v) => (v > 50 ? "red" : v > 30 ? "warn" : "ok"), "CoinGecko top holders, pools excluded");
}

function age(secs: number) {
  if (secs < 3_600) return `${Math.floor(secs / 60)}m`;
  if (secs < DAY_SECS) return `${Math.floor(secs / 3_600)}h`;
  return `${Math.floor(secs / DAY_SECS)}d`;
}

export function checks(s: TokenSafety): Check[] {
  return [
    { label: "Mint authority", value: flagValue(s.mintAuthority, "present", "revoked"), level: flagLevel(s.mintAuthority, "red"), source: INFO },
    { label: "Freeze authority", value: flagValue(s.freezeAuthority, "present", "revoked"), level: flagLevel(s.freezeAuthority, "red"), source: INFO },
    { label: "Honeypot", value: flagValue(s.honeypot, "yes", "no"), level: flagLevel(s.honeypot, "red"), source: INFO },
    { label: "Dev sold", value: flagValue(s.devSold, "yes", "no"), level: flagLevel(s.devSold, "warn"), source: "CoinGecko dev wallet trades" },
    top10(s),
    num("Dev holding", s.devHoldingPct, pct, (v) => (v > 5 ? "warn" : "ok"), INFO),
    num("Token age", s.tokenAgeSecs, age, (v) => (v < DAY_SECS ? "warn" : "ok"), "CoinGecko earliest pool"),
    num("Liquidity", s.liquidityUsd, formatCompactUsd, (v) => (v < 50_000 ? "warn" : "ok"), "CoinGecko main pool"),
    num("GT score", s.gtScore, (v) => formatNumber(v, 0), (v) => (v < 30 ? "warn" : "ok"), INFO),
  ];
}

/** Why a one-click buy refuses this token; undefined = no known blocker (unknown flags are shown, not blocked). */
export function buyBlock(s: TokenSafety): string | undefined {
  if (s.freezeAuthority === "yes") return "freeze authority is on, the issuer can lock your tokens";
  if (s.honeypot === "yes") return "it is flagged as unsellable (honeypot)";
}

export function counts(list: Check[]) {
  return { red: list.filter((c) => c.level === "red").length, warn: list.filter((c) => c.level === "warn").length };
}
