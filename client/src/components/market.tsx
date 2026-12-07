import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import { formatPct } from "@/lib/format";
import { VENUE_LABEL, type Venue, type VenueStatus } from "@/model";
import pacificaLogo from "@/assets/venues/pacifica.png";
import phoenixLogo from "@/assets/venues/phoenix.png";
import jupiterLogo from "@/assets/venues/jupiter.svg";

/** green ok · amber stale · grey disconnected · blue connect CTA (UI.md §2) */
export const STATUS_DOT: Record<VenueStatus, string> = {
  ok: "bg-pos",
  stale: "bg-warn",
  disconnected: "bg-neutral-500",
  needs_key: "bg-up",
};

export const VENUE_LOGO: Record<Venue, string> = {
  pacifica: pacificaLogo,
  phoenix: phoenixLogo,
  jupiter_predict: jupiterLogo,
};

export function VenueLogo({ venue, size = 14, className }: { venue: Venue; size?: number; className?: string }) {
  return (
    <img
      src={VENUE_LOGO[venue]}
      alt={VENUE_LABEL[venue]}
      title={VENUE_LABEL[venue]}
      width={size}
      height={size}
      className={cn("shrink-0 rounded-[4px]", className)}
      style={{ width: size, height: size }}
    />
  );
}

/** Coin mark: letter tile (real coin logos later). */
// ponytail: Hyperliquid's public coin CDN covers every perp symbol; swap for venue-supplied logo URLs once real APIs land.
const coinLogoUrl = (symbol: string) => `https://app.hyperliquid.xyz/coins/${symbol}.svg`;

/** Coin logo fetched by symbol; letter tile if it fails to load (unknown coin, offline). */
export function CoinIcon({ symbol, size = 20, className }: { symbol: string; size?: number; className?: string }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [symbol]);
  if (!failed)
    return (
      <img
        src={coinLogoUrl(symbol)}
        alt=""
        width={size}
        height={size}
        onError={() => setFailed(true)}
        className={cn("shrink-0 rounded-full", className)}
        style={{ width: size, height: size }}
      />
    );
  return (
    <span
      aria-hidden
      className={cn("flex shrink-0 items-center justify-center rounded-md bg-panel-2 font-semibold text-foreground", className)}
      style={{ width: size, height: size, fontSize: Math.round(size * 0.45) }}
    >
      {symbol[0]}
    </span>
  );
}

/** Signed change in pos/neg colour; sign always shown (never colour-only). */
export function ChangeText({ value, className }: { value: number; className?: string }) {
  return <span className={cn("font-mono", value >= 0 ? "text-pos" : "text-neg", className)}>{formatPct(value)}</span>;
}

const FLASH_MS = 400;

/** Text flashes pos/neg for 400ms when `value` moves, then returns to foreground. */
export function FlashNumber({ value, children, className }: { value: number; children: React.ReactNode; className?: string }) {
  const previous = useRef(value);
  const [flash, setFlash] = useState<"up" | "down" | null>(null);

  useEffect(() => {
    if (value === previous.current) return;
    setFlash(value > previous.current ? "up" : "down");
    previous.current = value;
    const id = setTimeout(() => setFlash(null), FLASH_MS);
    return () => clearTimeout(id);
  }, [value]);

  return (
    <span
      className={cn(
        "font-mono transition-colors duration-150",
        flash === "up" && "text-pos",
        flash === "down" && "text-neg",
        className,
      )}
    >
      {children}
    </span>
  );
}
