// Number formatting. Never colour-only: signed values always carry "+" or "−".
const MINUS = "−";

const usdFormatters = new Map<number, Intl.NumberFormat>();
function usdFormatter(decimals: number) {
  let f = usdFormatters.get(decimals);
  if (!f) {
    f = new Intl.NumberFormat("en-US", { minimumFractionDigits: decimals, maximumFractionDigits: decimals });
    usdFormatters.set(decimals, f);
  }
  return f;
}

export function formatNumber(value: number, decimals = 2) {
  return usdFormatter(decimals).format(value);
}

export function formatUsd(value: number, decimals = 2) {
  const sign = value < 0 ? MINUS : "";
  return `${sign}$${formatNumber(Math.abs(value), decimals)}`;
}

export function formatSignedUsd(value: number, decimals = 2) {
  return `${value < 0 ? MINUS : "+"}$${formatNumber(Math.abs(value), decimals)}`;
}

/** fraction → "+0.76%" */
export function formatPct(fraction: number, decimals = 2) {
  const sign = fraction < 0 ? MINUS : "+";
  return `${sign}${formatNumber(Math.abs(fraction) * 100, decimals)}%`;
}

/** 0–1 price → "42¢" */
export function formatCents(price: number) {
  return `${formatNumber(price * 100, price < 0.1 ? 1 : 0)}¢`;
}

export function formatCompactUsd(value: number) {
  const abs = Math.abs(value);
  const sign = value < 0 ? MINUS : "";
  if (abs >= 1e9) return `${sign}$${formatNumber(abs / 1e9, 2)}B`;
  if (abs >= 1e6) return `${sign}$${formatNumber(abs / 1e6, 2)}M`;
  if (abs >= 1e3) return `${sign}$${formatNumber(abs / 1e3, 1)}k`;
  return `${sign}$${formatNumber(abs, 2)}`;
}

export function formatTimeAgo(ms: number, now = Date.now()) {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

/** ms until target → "2d 4h" / "3h 12m" / "4m 05s" */
export function formatCountdown(targetMs: number, now = Date.now()) {
  const s = Math.max(0, Math.floor((targetMs - now) / 1000));
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m ${String(s % 60).padStart(2, "0")}s`;
}

export function shortKey(pubkey: string) {
  return `${pubkey.slice(0, 4)}…${pubkey.slice(-4)}`;
}
