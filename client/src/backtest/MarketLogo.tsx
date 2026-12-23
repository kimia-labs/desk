import { CoinIcon, VenueLogo } from "@/components/market";
import type { Venue } from "@/model";
import { marketById } from "@/store/market";

/** Token logo for a run's market id ("pacifica:BTC"), optionally with its venue's; works for markets no longer listed. */
export function MarketLogo({ id, size = 14, withVenue }: { id: string; size?: number; withVenue?: boolean }) {
  const market = marketById(id);
  const [venue, symbol] = [id.slice(0, id.indexOf(":")) as Venue, id.slice(id.indexOf(":") + 1)];
  return (
    <span className="inline-flex shrink-0 items-center gap-1">
      <CoinIcon symbol={market?.kind === "spot" ? market.name : symbol} src={market?.image} size={size} />
      {withVenue && <VenueLogo venue={venue} size={Math.round(size * 0.85)} />}
    </span>
  );
}
