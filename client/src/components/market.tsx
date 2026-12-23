import { useEffect, useReducer, useRef, useState } from "react";
import { coinLogoUrls, isBlackArt } from "@/lib/coinLogos";
import { cn } from "@/lib/utils";
import { formatPct } from "@/lib/format";
import { VENUE_LABEL, type Venue, type VenueStatus } from "@/model";
import pacificaLogo from "@/assets/venues/pacifica.png";
import phoenixLogo from "@/assets/venues/phoenix.png";
import jupiterLogo from "@/assets/venues/jupiter.svg";
import hyperliquidLogo from "@/assets/venues/hyperliquid.svg";

/** green ok · amber stale · grey disconnected · white connect CTA */
export const STATUS_DOT: Record<VenueStatus, string> = {
  ok: "bg-pos",
  stale: "bg-warn",
  disconnected: "bg-neutral-500",
  needs_key: "bg-up",
};

/** null = no bundled logo; Solana uses the SOL coin logo. */
export const VENUE_LOGO: Record<Venue, string | null> = {
  pacifica: pacificaLogo,
  phoenix: phoenixLogo,
  hyperliquid: hyperliquidLogo,
  jupiter_predict: jupiterLogo,
  solana: null,
};

type LogoProps = { size?: number; className?: string };

export function VenueLogo({ venue, size = 14, className }: { venue: Venue } & LogoProps) {
  if (venue === "solana") {
    return (
      <span role="img" aria-label={VENUE_LABEL.solana} title={VENUE_LABEL.solana} className={cn("inline-flex shrink-0", className)}>
        <CoinIcon symbol="SOL" size={size} />
      </span>
    );
  }
  return <LogoTile logo={VENUE_LOGO[venue]} label={VENUE_LABEL[venue]} size={size} className={className} />;
}

/** Exchange in CoinGecko data: one of our venues, else a letter tile. */
export function ExchangeLogo({ exchange, size = 14, className }: { exchange: string } & LogoProps) {
  if (exchange in VENUE_LOGO) return <VenueLogo venue={exchange as Venue} size={size} className={className} />;
  return <LogoTile logo={null} label={exchange} size={size} className={className} />;
}

function LogoTile({ logo, label, size, className }: { logo: string | null; label: string; size: number; className?: string }) {
  if (!logo) {
    return (
      <span
        role="img"
        aria-label={label}
        title={label}
        className={cn("flex shrink-0 items-center justify-center rounded-[4px] bg-panel-2 font-semibold text-muted-foreground", className)}
        style={{ width: size, height: size, fontSize: Math.round(size * 0.6) }}
      >
        {label.charAt(0).toUpperCase()}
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

/** Near-black art that vanishes on our dark panels. */
const DARK_LOGOS = new Set(["FARTCOIN"]);

/** Logo URLs that didn't load this session: skip them at once. */
const missingLogos = new Set<string>();

/**
 * Coin logo (`src`, else by symbol), else a letter avatar. Logo hosts answer unknown symbols with 200 + HTML,
 * which WebKit may not flag, so a loaded image with no width counts as missing too.
 */
export function CoinIcon({ symbol, src, size = 20, className }: { symbol: string; src?: string; size?: number; className?: string }) {
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const url = coinLogoUrls(symbol, src).find((u) => !missingLogos.has(u));
  const markMissing = () => {
    if (url) missingLogos.add(url);
    rerender();
  };

  if (!url) return <LetterAvatar symbol={symbol} size={size} className={className} />;
  return (
    <img
      src={url}
      alt=""
      width={size}
      height={size}
      onError={markMissing}
      onLoad={(e) => e.currentTarget.naturalWidth === 0 && markMissing()}
      className={cn("shrink-0 rounded-full", DARK_LOGOS.has(symbol) && "ring-1 ring-foreground/40 brightness-200", isBlackArt(url) && "bg-foreground/85", className)}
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
  return <span className={cn("tabular-nums", value >= 0 ? "text-pos" : "text-neg", className)}>{formatPct(value)}</span>;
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
        "tabular-nums transition-colors duration-150",
        flash === "up" && "text-pos",
        flash === "down" && "text-neg",
        className,
      )}
    >
      {children}
    </span>
  );
}
