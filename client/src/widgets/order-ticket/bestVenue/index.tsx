import { IconCheck } from "@tabler/icons-react";
import { VenueLogo } from "@/components/market";
import { Button } from "@/components/ui/button";
import { FUNDING_HOURS, routeText, sizeText, type Comparison, type Route, type RouteLeg } from "@/lib/bestVenue";
import { formatNumber, formatSignedUsd, formatUsd } from "@/lib/format";
import { VENUE_LABEL } from "@/model";
import { sentLeverage } from "../leverage";
import { liqText } from "../liq";

const bps = (usd: number, of: RouteLeg) => formatNumber((usd / (of.fill * of.size)) * 10_000, 1);
const ROW = "flex w-full flex-col gap-0.5 rounded-md px-2 py-1 text-left";

type Props = {
  comparison: Comparison;
  /** Where the pinned button sends. */
  selectedId: string | undefined;
  onSelect: (marketId: string) => void;
  /** Same block as the submit button: why nothing can be sent now. */
  blocked: string | null;
  hasTpsl: boolean;
  /** Opens the review; nothing goes out from here. */
  onSplit: (route: Route) => void;
};

/** One market order priced on every venue that lists the coin. A row picks where the pinned button sends. */
export function BestVenue({ comparison, selectedId, onSelect, blocked, hasTpsl, onSplit }: Props) {
  const { rows, best, split } = comparison;
  if (rows.length === 0) return null;
  return (
    <section aria-label="Venue comparison" className="flex flex-col gap-1 rounded-control bg-background/40 p-1.5">
      <p className="flex justify-between px-2 pt-0.5 text-[11px] text-muted-foreground">
        <span>Send at market to</span>
        <span title={`Slippage against the average mid, taker fee and ${FUNDING_HOURS}h of funding`}>Cost incl. {FUNDING_HOURS}h funding</span>
      </p>
      {rows.map(({ market, route, reason }) => {
        const name = (
          <span className="flex min-w-0 items-center gap-1.5">
            <VenueLogo venue={market.venue} />
            <span className="truncate">{VENUE_LABEL[market.venue]}</span>
          </span>
        );
        if (!route) {
          return (
            <div key={market.id} className={`${ROW} text-muted-foreground`}>
              <span className="flex items-center justify-between gap-2">
                {name}
                <span className="shrink-0 text-[11px]">{reason}</span>
              </span>
            </div>
          );
        }
        const [leg] = route.legs;
        const isSelected = market.id === selectedId;
        return (
          <button
            key={market.id}
            type="button"
            aria-pressed={isSelected}
            onClick={() => onSelect(market.id)}
            className={`${ROW} outline-none hover:bg-panel-2 focus-visible:ring-2 focus-visible:ring-ring ${isSelected ? "bg-panel-2" : ""}`}
          >
            <span className="flex items-center justify-between gap-2">
              <span className="flex min-w-0 items-center gap-1.5">
                {name}
                {route === best && <span className="rounded-[4px] bg-pos/15 px-1 text-[10px] font-medium text-pos">Best</span>}
              </span>
              <span className="flex shrink-0 items-center gap-1 tabular-nums">
                {formatUsd(route.costUsd)} · {formatNumber(route.bps, 1)} bps
                <IconCheck className={`h-3 w-3 ${isSelected ? "" : "invisible"}`} aria-hidden />
              </span>
            </span>
            <span className="flex justify-between gap-2 tabular-nums text-[11px] text-muted-foreground">
              <span>
                {/* this venue's size step cut the size: say what it would really send */}
                {leg.size < route.input.size * (1 - 1e-9) && `${sizeText(leg.size, market)} (${formatUsd(leg.size * leg.fill)}) @ `}
                {formatNumber(leg.fill, market.decimals)}
              </span>
              <span>
                fee {bps(leg.feeUsd, leg)} · funding {bps(leg.fundingUsd, leg)}
              </span>
            </span>
          </button>
        );
      })}
      {split && (
        <Button
          size="sm"
          variant="secondary"
          className="h-auto min-h-7 flex-col gap-0 py-1 whitespace-normal"
          disabled={blocked !== null}
          title={blocked ?? undefined}
          onClick={() => onSplit(split)}
        >
          <span>Split: {routeText(split)}</span>
          <span className="text-[11px] font-normal text-muted-foreground">
            {split.savesUsd === undefined ? "No single venue can take it all" : `Saves ${formatUsd(split.savesUsd)}, ${split.legs.length} orders`}
            {hasTpsl && ". TP / SL set on each venue"}
          </span>
        </Button>
      )}
    </section>
  );
}

/** Review dialog rows: every order that will be sent, then the total. */
export function routeRows(route: Route): [string, string][] {
  return [
    ...route.legs.map((l): [string, string] => [
      VENUE_LABEL[l.market.venue],
      `${sizeText(l.size, l.market)} ${l.market.symbol} @ ~${formatNumber(l.fill, l.market.decimals)}`,
    ]),
    ["Order value", formatUsd(route.legs.reduce((s, l) => s + l.size * l.fill, 0))],
    ...(route.input.reduceOnly ? [] : route.legs).map((l): [string, string] => [
      `Est. liq. ${VENUE_LABEL[l.market.venue]}`,
      liqText(l.market, route.input.side, l.size, l.fill, l.feeUsd, sentLeverage(l.market, route.input)),
    ]),
    ["Fees", formatUsd(route.legs.reduce((s, l) => s + l.feeUsd, 0))],
    [`Funding, ${FUNDING_HOURS}h`, formatSignedUsd(-route.legs.reduce((s, l) => s + l.fundingUsd, 0))],
    ["Margin req.", formatUsd(route.legs.reduce((s, l) => s + l.marginUsd, 0))],
  ];
}
