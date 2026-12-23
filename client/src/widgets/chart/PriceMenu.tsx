import { toast } from "sonner";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { useAsk } from "@/components/useAsk";
import { formatNumber } from "@/lib/format";
import { setTpsl, TPSL_LABEL, type TpslLeg } from "@/lib/tradeActions";
import { decimal } from "@/lib/trading";
import { VENUE_LABEL, type Market, type MarketRef, type Position } from "@/model";
import { useAccount } from "@/store/account";
import { addRule, useAlerts } from "@/store/alerts";
import type { LinkColor } from "@/store/boards";
import { useUi } from "@/store/ui";
import { exitNote } from "@/widgets/positions/TpslCell";
import { priceDecimals } from "./orderLines";
import { PointMenu, type Point } from "./PointMenu";
import { alertAt, exitLegAt, hasStopEntries, stopSideAt } from "./priceActions";

// C9: right-click the plot → use that price. Entries fill in the linked ticket (it keeps its size);
// a stop-loss or take-profit goes to the open position at once; an alert joins the Alerts widget's rules.

/** Price under the crosshair (on tick) and the last price when the menu opened. */
export type PricePick = { at: Point; price: number; last?: number };

const BUY = { side: "long", label: "Limit buy" } as const;
const SELL = { side: "short", label: "Limit sell" } as const;
const STOP_LABEL = { long: "Stop buy", short: "Stop sell" };
const EXIT_LABEL: Record<TpslLeg, string> = { stopLoss: "Stop-loss", takeProfit: "Take-profit" };

/** Below the last price a buy rests, above it a sell: that one comes first. */
const sidesFor = ({ price, last }: PricePick) => (last !== undefined && price > last ? [SELL, BUY] : [BUY, SELL]);

type Props = { pick: PricePick | null; market: Market; marketRef: MarketRef; link: LinkColor; onClose: () => void };

export function PriceMenu({ pick, market, marketRef, link, onClose }: Props) {
  const { ask, dialog } = useAsk();
  const desk = useAccount((s) => s.desk);
  const price = pick ? formatNumber(pick.price, priceDecimals(market)) : "";
  const at = <span className="tabular-nums">{price}</span>;
  const isMerged = marketRef.venue === "merged";
  const positions = (desk?.venues ?? [])
    .filter((v) => isMerged || v.venue === market.venue)
    .flatMap((v) => v.positions)
    .filter((p) => p.kind === "perp" && p.symbol === market.symbol);
  const exits = pick ? positions.flatMap((position) => ({ position, leg: exitLegAt(position, pick.price) })) : [];
  const stopSide = pick && market.kind === "perp" ? stopSideAt(pick.price, pick.last) : null;
  const alert = pick && alertAt(pick.price, pick.last);

  const setExit = (position: Position, leg: TpslLeg, to: number) => {
    const legs = { [leg]: { triggerPrice: decimal(to, priceDecimals(market)), limitPrice: null } };
    ask(exitNote(position, legs), { title: `Set ${TPSL_LABEL[leg]} at ${formatNumber(to, priceDecimals(market))}?`, confirmLabel: "Set", run: () => void setTpsl(position, legs, "chart") });
  };
  const addAlert = () => {
    if (!alert) return;
    const isThere = useAlerts.getState().rules.some((r) => r.kind === "price" && r.marketId === market.id && r.px === alert.px && r.above === alert.above);
    if (isThere) return void toast.info("That alert is already set");
    addRule({ id: crypto.randomUUID(), kind: "price", marketId: market.id, label: market.name, ...alert });
    toast.success(`Alert when ${market.name} is ${alert.above ? "above" : "below"} ${price}`);
  };

  return (
    <>
      <PointMenu at={pick?.at ?? null} onClose={onClose}>
        {pick && (
          <>
            {sidesFor(pick).map(({ side, label }) => (
              <DropdownMenuItem key={side} onSelect={() => useUi.getState().sendTicketIntent({ link, market: marketRef, side, price: pick.price, canPlace: true })}>
                {label} @ {at}
              </DropdownMenuItem>
            ))}
            {stopSide &&
              (hasStopEntries(market.venue) ? (
                <DropdownMenuItem onSelect={() => useUi.getState().sendTicketIntent({ link, market: marketRef, side: stopSide, price: pick.price, isStop: true })}>
                  {STOP_LABEL[stopSide]} @ {at}
                </DropdownMenuItem>
              ) : (
                <DropdownMenuItem disabled>No stop entries on {VENUE_LABEL[market.venue]}</DropdownMenuItem>
              ))}
            {exits.map(
              ({ position, leg }) =>
                leg && (
                  <DropdownMenuItem key={`${position.venue}:${position.side}`} onSelect={() => setExit(position, leg, pick.price)}>
                    {EXIT_LABEL[leg]} for {position.side} {isMerged ? `on ${VENUE_LABEL[position.venue]} ` : ""}@ {at}
                  </DropdownMenuItem>
                ),
            )}
            {alert && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={addAlert}>Alert @ {at}</DropdownMenuItem>
              </>
            )}
          </>
        )}
      </PointMenu>
      {dialog}
    </>
  );
}
