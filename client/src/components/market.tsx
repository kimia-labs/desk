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

/** null = no bundled logo; shown as a letter tile. */
export const VENUE_LOGO: Record<Venue, string | null> = {
  pacifica: pacificaLogo,
  phoenix: phoenixLogo,
  jupiter_predict: jupiterLogo,
  solana: null,
};

export function VenueLogo({ venue, size = 14, className }: { venue: Venue; size?: number; className?: string }) {
  const logo = VENUE_LOGO[venue];
  const label = VENUE_LABEL[venue];
  if (!logo) {
    return (
      <span
        role="img"
        aria-label={label}
        title={label}
        className={cn("flex shrink-0 items-center justify-center rounded-[4px] bg-panel-2 font-semibold text-muted-foreground", className)}
        style={{ width: size, height: size, fontSize: Math.round(size * 0.6) }}
      >
        {label.charAt(0)}
      </span>
    );
  }
  return (
    <img
      src={logo}
      alt={label}
      title={label}
      width={size}
      height={size}
      className={cn("shrink-0 rounded-[4px]", className)}
      style={{ width: size, height: size }}
    />
  );
}

// ponytail: Hyperliquid's public coin CDN covers HL-listed coins only; add venue-supplied logo URLs when venues expose them.
const coinLogoUrl = (symbol: string) => `https://app.hyperliquid.xyz/coins/${symbol}.svg`;

/** Logo URLs that didn't load this session: skip the request and show the letter at once. */
const missingLogos = new Set<string>();

/**
 * Coin logo (`src`, e.g. a spot token's CoinGecko image, else by symbol), else a round letter
 * avatar. The CDN answers unknown symbols (stocks, Phoenix-only coins) with 200 + an HTML page, which WebKit may not report as an error, so a
 * loaded image with no width counts as missing too.
 */
export function CoinIcon({ symbol, src, size = 20, className }: { symbol: string; src?: string; size?: number; className?: string }) {
  const url = src ?? coinLogoUrl(symbol);
  const [isMissing, setMissing] = useState(() => missingLogos.has(url));
  useEffect(() => setMissing(missingLogos.has(url)), [url]);
  const markMissing = () => {
    missingLogos.add(url);
    setMissing(true);
  };

  if (isMissing) return <LetterAvatar symbol={symbol} size={size} className={className} />;
  return (
    <img
      src={url}
      alt=""
      width={size}
      height={size}
      onError={markMissing}
      onLoad={(e) => e.currentTarget.naturalWidth === 0 && markMissing()}
      className={cn("shrink-0 rounded-full", className)}
      style={{ width: size, height: size }}
    />
  );
}

function LetterAvatar({ symbol, size, className }: { symbol: string; size: number; className?: string }) {
  return (
    <span
      aria-hidden
      className={cn("flex shrink-0 items-center justify-center rounded-full bg-panel-2 font-semibold text-muted-foreground", className)}
      style={{ width: size, height: size, fontSize: Math.round(size * 0.45) }}
    >
      {symbol.charAt(0).toUpperCase()}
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
