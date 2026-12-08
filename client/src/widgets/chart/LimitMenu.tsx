import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { formatNumber } from "@/lib/format";
import type { Market, MarketRef } from "@/model";
import type { LinkColor } from "@/store/boards";
import { useUi } from "@/store/ui";
import { priceDecimals } from "./orderLines";
import { PointMenu, type Point } from "./PointMenu";

// C9: right-click the plot → prefill the linked ticket with a limit at that price (it keeps its size).

/** Price under the crosshair (on tick) and the last price when the menu opened. */
export type LimitPick = { at: Point; price: number; last?: number };

const BUY = { side: "long", label: "Limit buy" } as const;
const SELL = { side: "short", label: "Limit sell" } as const;

/** Below the last price a buy rests, above it a sell: that one comes first. */
const sidesFor = ({ price, last }: LimitPick) => (last !== undefined && price > last ? [SELL, BUY] : [BUY, SELL]);

type Props = { pick: LimitPick | null; market: Market; marketRef: MarketRef; link: LinkColor; onClose: () => void };

export function LimitMenu({ pick, market, marketRef, link, onClose }: Props) {
  const price = pick ? formatNumber(pick.price, priceDecimals(market)) : "";
  return (
    <PointMenu at={pick?.at ?? null} onClose={onClose}>
      {pick &&
        sidesFor(pick).map(({ side, label }) => (
          <DropdownMenuItem key={side} onSelect={() => useUi.getState().sendTicketIntent({ link, market: marketRef, side, price: pick.price })}>
            {label} @ <span className="font-mono tabular-nums">{price}</span>
          </DropdownMenuItem>
        ))}
    </PointMenu>
  );
}
