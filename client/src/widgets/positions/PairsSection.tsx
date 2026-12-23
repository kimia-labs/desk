import { useState } from "react";
import { toast } from "sonner";
import { IconAlertTriangle, IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { VenueLogo } from "@/components/market";
import { useSubs } from "@/data/connect";
import { source, toErrorDto } from "@/data/source";
import type { PairState } from "@/gen";
import { formatNumber, formatSignedUsd } from "@/lib/format";
import { DRIFT_ALERT, LIQ_ALERT, pairCoin, pairMetrics, type LegMetrics } from "@/lib/pairs";
import { authorize } from "@/lib/touchId";
import { cn } from "@/lib/utils";
import { VENUE_LABEL } from "@/model";
import { usePositions } from "@/store/account";
import { putPair } from "@/store/pairs";
import { useSampledTickers } from "@/store/useSampledTickers";

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 py-1.5 whitespace-nowrap";
const num = "font-mono tabular-nums";
const COLUMNS = ["Pair", "Long / Short", "Size", "Net delta", "uPnL", "Funding", "Liq. dist (L / S)", "Status"];

const sizeText = (size: number) => formatNumber(size, size < 1 ? 4 : 2);
const pctText = (f: number | undefined) => (f === undefined ? "—" : `${formatNumber(f * 100, 1)}%`);
const canClose = (p: PairState) => p.status === "open" || p.status === "unhedged";

/** Held funding-arb pairs: sticky banner for unhedged ones, then one row per pair. */
export function PairsSection({ pairs }: { pairs: PairState[] }) {
  const [closing, setClosing] = useState<PairState | null>(null);
  const unhedged = pairs.filter((p) => p.status === "unhedged");
  return (
    <>
      {unhedged.length > 0 && (
        <div className="sticky top-0 z-10 mb-2 flex flex-col gap-1">
          {unhedged.map((p) => (
            <div key={p.id} role="alert" className="flex items-center gap-2 rounded-control bg-neg px-3 py-2 text-neutral-50">
              <IconAlertTriangle className="h-4 w-4 shrink-0" aria-hidden />
              <span className="min-w-0 flex-1">
                <span className="font-semibold">{pairCoin(p)} pair unhedged.</span> {p.message ?? "One leg is exposed."}
              </span>
              <Button size="xs" variant="secondary" onClick={() => setClosing(p)}>
                Close both
              </Button>
            </div>
          ))}
        </div>
      )}
      <PairsTable pairs={pairs} onClose={setClosing} />
      <CloseBothDialog pair={closing} onDone={() => setClosing(null)} />
    </>
  );
}

function PairsTable({ pairs, onClose }: { pairs: PairState[]; onClose: (p: PairState) => void }) {
  const positions = usePositions();
  const tickers = useSampledTickers();
  useSubs(pairs.flatMap((p) => (p.long.venue === "solana" ? [{ type: "ticker" as const, venue: p.long.venue, symbol: p.long.symbol }] : [])));
  return (
    <table className="mb-4 w-full">
      <caption className="pb-1 text-left text-muted-foreground">Funding pairs</caption>
      <thead className="border-b border-line">
        <tr>
          {COLUMNS.map((c) => (
            <th key={c} className={th}>
              {c}
            </th>
          ))}
          <th className={th}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {pairs.map((p) => {
          const m = pairMetrics(p, positions, tickers);
          return (
            <tr key={p.id} className="hover:bg-panel-2/50">
              <td className={cn(td, "font-medium")}>{pairCoin(p)}</td>
              <td className={td}>
                <span className="inline-flex items-center gap-1">
                  <VenueLogo venue={p.long.venue} /> <span className="text-pos">L</span>
                  <span className="text-muted-foreground">/</span>
                  <VenueLogo venue={p.short.venue} /> <span className="text-neg">S</span>
                </span>
              </td>
              <td className={cn(td, num)}>
                {sizeText(Number(p.long.size))} / {sizeText(Number(p.short.size))}
              </td>
              <td className={cn(td, num, m.drift > DRIFT_ALERT && "text-warn")}>{formatNumber(m.netDelta, 4)}</td>
              <td className={cn(td, num, m.uPnl >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(m.uPnl)}</td>
              <td className={cn(td, num, m.fundingUsd >= 0 ? "text-pos" : "text-neg")}>
                {formatSignedUsd(m.fundingUsd)}
                {m.fundingEstimated && <span className="ml-1 text-muted-foreground">est.</span>}
              </td>
              <td className={cn(td, num)}>
                <Liq leg={m.long} /> / <Liq leg={m.short} />
              </td>
              <td className={cn(td, "capitalize", p.status === "unhedged" ? "text-neg" : "text-muted-foreground")}>{p.status}</td>
              <td className={cn(td, "text-right")}>
                <Button size="xs" variant="secondary" disabled={!canClose(p)} aria-label={`Close both legs of the ${pairCoin(p)} pair`} onClick={() => onClose(p)}>
                  Close both
                </Button>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function Liq({ leg }: { leg: LegMetrics }) {
  return <span className={cn(leg.liqDistance !== undefined && leg.liqDistance < LIQ_ALERT && "text-neg")}>{pctText(leg.liqDistance)}</span>;
}

function CloseBothDialog({ pair, onDone }: { pair: PairState | null; onDone: () => void }) {
  const [pending, setPending] = useState(false);
  const coin = pair ? pairCoin(pair) : "";
  const confirm = async () => {
    if (!pair || pending) return;
    setPending(true);
    try {
      if (!(await authorize(`Close ${coin} funding pair`))) return void toast.info("Close cancelled");
      const closed = await source.pairClose(pair.id);
      putPair(closed);
      if (closed.status === "closed") toast.success(`${coin} pair closed`);
      else toast.error(`${coin} pair ${closed.status}: ${closed.message ?? "check Positions"}`, { duration: Infinity });
    } catch (e) {
      toast.error(`Close ${coin} pair failed: ${toErrorDto(e).message}`, { duration: Infinity });
    } finally {
      setPending(false);
      onDone();
    }
  };
  return (
    <Dialog open={pair !== null} onOpenChange={(open) => !open && !pending && onDone()}>
      <DialogContent showCloseButton={!pending}>
        <DialogHeader>
          <DialogTitle>Close {coin} pair</DialogTitle>
          <DialogDescription>
            {pair &&
              `Reduce-only market orders on both legs: sell ${pair.long.size} on ${VENUE_LABEL[pair.long.venue]}, buy ${pair.short.size} on ${VENUE_LABEL[pair.short.venue]}.`}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="secondary" disabled={pending} onClick={onDone}>
            Cancel
          </Button>
          <Button variant="destructive" disabled={pending} onClick={confirm}>
            {pending && <IconLoader2 className="animate-spin" aria-hidden />}
            {pending ? "Closing…" : "Close both"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
