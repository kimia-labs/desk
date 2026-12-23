import { iconOf, isToken } from "@/lib/venueSpot";
import type { ReactNode } from "react";
import { CoinIcon, VenueLogo } from "@/components/market";
import { TokenIcon } from "@/components/TokenIcon";
import type { Venue } from "@/model";
import { marketById } from "@/store/market";

type Props = { venue: Venue; symbol: string; size?: number; children?: ReactNode };

/** Coin logo, name, then a smaller venue logo: the leading logo always says what is traded. */
export function MarketName({ venue, symbol, size = 16, children }: Props) {
  const market = marketById(`${venue}:${symbol}`);
  // a prediction has no coin
  const hasCoin = venue !== "jupiter_predict";
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5">
      {hasCoin && (market && isToken(market) ? <TokenIcon mint={symbol} symbol={market.name} size={size} className="" /> : <CoinIcon {...(market ? iconOf(market) : { symbol })} size={size} />)}
      <span className="truncate">{children ?? market?.name ?? symbol}</span>
      <VenueLogo venue={venue} size={Math.round(size * 0.75)} />
    </span>
  );
}
