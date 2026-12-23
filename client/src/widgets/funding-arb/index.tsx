import { useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { CoinIcon } from "@/components/market";
import { FeedGate, WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { formatNumber, formatPct } from "@/lib/format";
import { DEFAULT_HOLD_HOURS, arbRows, holdLabel, type ArbRow } from "@/lib/pairs";
import { cn } from "@/lib/utils";
import { useMarket } from "@/store/market";
import { useSampledTickers } from "@/store/useSampledTickers";
import type { WidgetModule } from "@/widgets/types";
import { PairTicket } from "./PairTicket";

type Config = { holdHours: number };

const VENUES = ["pacifica", "phoenix"] as const;
const th = "sticky top-0 bg-panel px-2 py-1.5 font-normal text-muted-foreground";
const num = "px-2 text-right font-mono tabular-nums whitespace-nowrap";

const rate = (r: number | undefined) => (r === undefined ? "—" : formatPct(r, 4));
const apr = (r: number | undefined) => (r === undefined ? "—" : formatPct(r));
const tone = (r: number | undefined) => r !== undefined && (r >= 0 ? "text-pos" : "text-neg");

function View({ config }: { config: Config }) {
  const holdHours = config.holdHours > 0 ? config.holdHours : DEFAULT_HOLD_HOURS;
  const markets = useMarket((s) => s.markets);
  const ready = useMarket((s) => s.ready);
  // ticker-free pass: a stable market set (and sub key) that doesn't reshuffle as rates move
  const listed = useMemo(() => arbRows(markets, {}, holdHours), [markets, holdHours]);
  useSubs(listed.flatMap((r) => [tickerSub(r.pacifica), tickerSub(r.phoenix)]));
  const tickers = useSampledTickers();
  const rows = arbRows(markets, tickers, holdHours);
  const [opening, setOpening] = useState<ArbRow | null>(null);

  if (!ready) return <WidgetLoading />;
  if (rows.length === 0) return <WidgetEmpty message="No coin is listed as a perp on both Pacifica and Phoenix." />;
  return (
    <FeedGate venues={[...VENUES]}>
      <div className="h-full overflow-auto">
        <table className="w-full text-[12px]">
          <thead>
            <tr>
              <th className={cn(th, "text-left")}>Coin</th>
              <th className={cn(th, "text-right")}>Pacifica 1h</th>
              <th className={cn(th, "text-right")}>Phoenix 1h</th>
              <th className={cn(th, "text-right")}>Spread APR</th>
              <th className={cn(th, "text-right")} title={`Spread APR minus round-trip taker fees spread over a ${holdLabel(holdHours)} hold`}>
                Net APR, {holdLabel(holdHours)} hold
              </th>
              <th className={cn(th, "text-right")}>Break-even (h)</th>
              <th className={th}>
                <span className="sr-only">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.coin} className="h-[var(--row-h)] hover:bg-panel-2/50">
                <td className="px-2">
                  <span className="inline-flex items-center gap-1.5 font-medium">
                    <CoinIcon symbol={r.coin} size={14} /> {r.coin}
                    {r.phoenix.symbol !== r.coin && <span className="text-muted-foreground">/ {r.phoenix.symbol}</span>}
                  </span>
                </td>
                <td className={cn(num, tone(r.pacificaRate))}>{rate(r.pacificaRate)}</td>
                <td className={cn(num, tone(r.phoenixRate))}>{rate(r.phoenixRate)}</td>
                <td className={num}>{apr(r.quote?.spreadApr)}</td>
                <td className={cn(num, tone(r.quote?.netApr))}>{apr(r.quote?.netApr)}</td>
                <td className={num}>{r.quote && Number.isFinite(r.quote.breakEvenHours) ? formatNumber(r.quote.breakEvenHours, 1) : "—"}</td>
                <td className="px-2 text-right">
                  <OpenButton row={r} onOpen={() => setOpening(r)} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <PairTicket row={opening} holdHours={holdHours} onClose={() => setOpening(null)} />
    </FeedGate>
  );
}

function OpenButton({ row, onOpen }: { row: ArbRow; onOpen: () => void }) {
  const reason = row.blocked ?? (row.quote ? undefined : "Waiting for both funding rates");
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span tabIndex={reason ? 0 : undefined} className="inline-block rounded-control outline-none focus-visible:ring-2 focus-visible:ring-ring">
          <Button size="xs" variant="secondary" disabled={reason !== undefined} aria-label={`Open ${row.coin} pair`} onClick={onOpen}>
            Open
          </Button>
        </span>
      </TooltipTrigger>
      {reason ? <TooltipContent>{reason}</TooltipContent> : null}
    </Tooltip>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  const [hours, setHours] = useState(String(config.holdHours));
  return (
    <div className="flex flex-col gap-1.5 text-[12px]">
      <Label htmlFor="funding-arb-hold">Hold period for net APR (hours)</Label>
      <NumericInput
        id="funding-arb-hold"
        decimals={0}
        min={1}
        value={hours}
        onChange={(v) => {
          setHours(v);
          if (Number(v) >= 1) onChange({ ...config, holdHours: Number(v) });
        }}
      />
      <p className="text-muted-foreground">Round-trip taker fees (open and close, both venues) are spread over this hold. 168 = 7 days.</p>
    </div>
  );
}

const fundingArb: WidgetModule<Config> = {
  type: "funding-arb",
  title: "Funding arb",
  group: "Market data",
  usesMarket: false,
  defaultConfig: { holdHours: DEFAULT_HOLD_HOURS },
  defaultSize: { w: 6, h: 8 },
  minSize: { w: 4, h: 4 },
  Settings,
  View,
};

export default fundingArb;
