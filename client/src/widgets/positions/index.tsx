import { Fragment, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { VenueLogo } from "@/components/market";
import { FeedGate, WalletGate, WidgetEmpty } from "@/board/WidgetStates";
import { formatCents, formatNumber, formatPct, formatSignedUsd, formatUsd } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type OpenOrder, type OrderRequest, type OrderResult, type Position, type Venue } from "@/model";
import { source, toErrorDto } from "@/data/source";
import { DEFAULT_SLIPPAGE_BPS, decimal, orderOutcome, stepDecimals } from "@/lib/trading";
import { useAccount, usePositions } from "@/store/account";
import { VENUES as ALL_VENUES, marketById } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";

type Config = { groupByVenue: boolean };

/** Position plus a stable key (desk snapshots are replaced every tick, so no object identity). */
type Row = Position & { key: string };

const rowKey = (p: Position) => `${p.venue}:${p.symbol}:${p.side}`;
const marketName = (p: Position) => marketById(`${p.venue}:${p.symbol}`)?.name ?? p.symbol;
const priceDecimals = (p: Position) => marketById(`${p.venue}:${p.symbol}`)?.decimals ?? 2;
const sizeText = (size: number) => formatNumber(size, size < 1 ? 4 : 2);
const sideLabel = (p: Position) => p.side[0].toUpperCase() + p.side.slice(1);
const costBasis = (p: Position) => (p.kind === "prediction" ? p.entry * p.size : p.margin);
const pnlPct = (p: Position) => (costBasis(p) > 0 ? p.uPnl / costBasis(p) : 0);

function closeReason(p: Position) {
  if (p.kind === "prediction") return `Sell ${sizeText(p.size)} ${sideLabel(p)} · ${marketName(p)}`;
  return `Close ${marketName(p)} ${p.side}`;
}

function Positions({ groupByVenue }: Config) {
  const positions = usePositions();
  const desk = useAccount((s) => s.desk);
  const orders = desk?.venues.flatMap((v) => v.openOrders) ?? [];
  const [closing, setClosing] = useState<string | null>(null);

  const rows: Row[] = positions.map((p) => ({ ...p, key: rowKey(p) }));
  const close = (r: Row) => setClosing(r.key);
  const closingRow = rows.find((r) => r.key === closing) ?? null;
  if (rows.length === 0 && orders.length === 0) return <WidgetEmpty message="No open positions" />;

  const perps = rows.filter((r) => r.kind !== "prediction");
  const predictions = rows.filter((r) => r.kind === "prediction");

  return (
    <div className="h-full overflow-auto p-3 text-[12px]">
      {perps.length > 0 && <PerpTable rows={perps} groupByVenue={groupByVenue} onClose={close} />}
      {predictions.length > 0 && <PredictionTable rows={predictions} onClose={close} />}
      {orders.length > 0 && <OrdersTable orders={orders} />}
      <CloseDialog row={closingRow} onDone={() => setClosing(null)} />
    </div>
  );
}

const STATUS_LABEL: Record<OpenOrder["status"], string> = {
  open: "Open",
  pending: "Pending",
  partially_filled: "Partly filled",
  filled: "Filled",
  cancelled: "Cancelled",
  rejected: "Rejected",
};

function OrdersTable({ orders }: { orders: OpenOrder[] }) {
  return (
    <table className="mt-4 w-full">
      <caption className="pb-1 text-left text-muted-foreground">Open orders</caption>
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Market</th>
          <th className={th}>Side</th>
          <th className={th}>Price</th>
          <th className={th}>Size</th>
          <th className={th}>Status</th>
          <th className={th}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {orders.map((o) => {
          const market = marketById(`${o.venue}:${o.symbol}`);
          const isPrediction = market?.kind === "prediction";
          const side = o.outcome ? `${o.side} ${o.outcome}` : o.side === "buy" ? "Long" : "Short";
          return (
            <tr key={o.venueOrderId} className="hover:bg-panel-2/50">
              <td className={cn(td, "max-w-64 truncate font-medium")} title={market?.name}>
                <span className="inline-flex items-center gap-1.5">
                  <VenueLogo venue={o.venue} /> {market?.name ?? o.symbol}
                </span>
              </td>
              <td className={cn(td, "capitalize")}>{side}</td>
              <td className={cn(td, num)}>
                {o.price === undefined ? "Market" : isPrediction ? formatCents(o.price) : formatNumber(o.price, market?.decimals ?? 2)}
              </td>
              <td className={cn(td, num)}>{sizeText(o.size)}</td>
              <td className={td}>{STATUS_LABEL[o.status]}</td>
              <td className={cn(td, "text-right")}>
                {/* Jupiter Predict pending orders can't be cancelled */}
                {o.status !== "pending" && <CancelButton order={o} label={market?.name ?? o.symbol} />}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function CancelButton({ order, label }: { order: OpenOrder; label: string }) {
  const [pending, setPending] = useState(false);
  const cancel = async () => {
    setPending(true);
    try {
      await source.cancelOrder(order.venue, order.symbol, order.venueOrderId);
      toast.success(`Cancelled order · ${label}`);
    } catch (e) {
      toast.error(`Cancel failed: ${toErrorDto(e).message}`);
    } finally {
      setPending(false);
    }
  };
  return (
    <Button size="xs" variant="secondary" disabled={pending} aria-label={`Cancel order ${label}`} onClick={cancel}>
      {pending ? "Cancelling…" : "Cancel"}
    </Button>
  );
}

function Pill({ positive, children }: { positive: boolean; children: ReactNode }) {
  return (
    <span className={cn("rounded-md px-1.5 py-0.5 font-medium", positive ? "bg-pos/15 text-pos" : "bg-neg/15 text-neg")}>
      {children}
    </span>
  );
}

function Pnl({ value, pct }: { value: number; pct?: number }) {
  return (
    <span className={cn("font-mono", value >= 0 ? "text-pos" : "text-neg")}>
      {formatSignedUsd(value)}
      {pct !== undefined && <span className="ml-1 opacity-80">{formatPct(pct)}</span>}
    </span>
  );
}

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 py-1.5 whitespace-nowrap";
const num = "font-mono tabular-nums";

/** Jupiter Predict resolved win: claim payout. */
function ClaimButton({ row }: { row: Row }) {
  const [pending, setPending] = useState(false);
  const claim = async () => {
    if (pending || !row.positionPubkey || !(await authorize(`Claim ${formatUsd(row.size)} · ${marketName(row)}`, { always: true }))) return;
    setPending(true);
    try {
      await source.jupiterClaim(row.positionPubkey);
      toast.success(`Claimed ${formatUsd(row.size)}`);
    } catch (e) {
      toast.error(`Claim failed: ${toErrorDto(e).message}`, { duration: Infinity });
    } finally {
      setPending(false);
    }
  };
  return (
    <Button size="xs" disabled={pending} className="bg-pos text-neutral-950 hover:bg-pos/90" aria-label={`Claim ${marketName(row)}`} onClick={claim}>
      Claim
    </Button>
  );
}

function CloseButton({ row, onClose }: { row: Row; onClose: (r: Row) => void }) {
  return (
    <Button size="xs" variant="secondary" aria-label={closeReason(row)} onClick={() => onClose(row)}>
      Close
    </Button>
  );
}

function groupRows(rows: Row[], groupByVenue: boolean): [Venue | null, Row[]][] {
  if (!groupByVenue) return [[null, rows]];
  return ALL_VENUES.map((v): [Venue, Row[]] => [v, rows.filter((r) => r.venue === v)]).filter(([, rs]) => rs.length > 0);
}

function PerpTable({ rows, groupByVenue, onClose }: { rows: Row[]; groupByVenue: boolean; onClose: (r: Row) => void }) {
  const totalPnl = rows.reduce((s, r) => s + r.uPnl, 0);
  const totalMargin = rows.reduce((s, r) => s + r.margin, 0);
  return (
    <table className="w-full">
      <caption className="pb-1 text-left text-muted-foreground">Perps</caption>
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Market</th>
          <th className={th}>Venue</th>
          <th className={th}>Side</th>
          <th className={th}>Size</th>
          <th className={th}>Entry</th>
          <th className={th}>Mark</th>
          <th className={th}>uPnL</th>
          <th className={th}>Liq. price</th>
          <th className={th}>Margin</th>
          <th className={th}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {groupRows(rows, groupByVenue).map(([venue, group]) => (
          <Fragment key={venue ?? "all"}>
            {venue && (
              <tr>
                <th colSpan={10} scope="colgroup" className="px-2 pt-2 pb-1 text-left font-medium text-muted-foreground">
                  {VENUE_LABEL[venue]}
                </th>
              </tr>
            )}
            {group.map((r) => (
              <tr key={r.key} className="hover:bg-panel-2/50">
                <td className={cn(td, "font-medium")}>{marketName(r)}</td>
                <td className={td}>
                  <VenueLogo venue={r.venue} />
                </td>
                <td className={td}>
                  <Pill positive={r.side === "long"}>{sideLabel(r)}</Pill>
                </td>
                <td className={cn(td, num)}>{sizeText(r.size)}</td>
                <td className={cn(td, num)}>{formatNumber(r.entry, priceDecimals(r))}</td>
                <td className={cn(td, num)}>{formatNumber(r.mark, priceDecimals(r))}</td>
                <td className={td}>
                  <Pnl value={r.uPnl} pct={pnlPct(r)} />
                </td>
                <td className={cn(td, num)}>{r.liqPx ? formatNumber(r.liqPx, priceDecimals(r)) : "—"}</td>
                <td className={cn(td, num)}>{formatUsd(r.margin)}</td>
                <td className={cn(td, "text-right")}>
                  <CloseButton row={r} onClose={onClose} />
                </td>
              </tr>
            ))}
          </Fragment>
        ))}
      </tbody>
      <tfoot className="border-t border-line">
        <tr>
          <th scope="row" colSpan={6} className={cn(th, "font-medium")}>
            Total
          </th>
          <td className={td}>
            <Pnl value={totalPnl} />
          </td>
          <td className={td} />
          <td className={cn(td, num)}>{formatUsd(totalMargin)}</td>
          <td className={td} />
        </tr>
      </tfoot>
    </table>
  );
}

function PredictionTable({ rows, onClose }: { rows: Row[]; onClose: (r: Row) => void }) {
  const totalValue = rows.reduce((s, r) => s + r.equityUsd, 0);
  const totalPnl = rows.reduce((s, r) => s + r.uPnl, 0);
  return (
    <table className="mt-4 w-full">
      <caption className="pb-1 text-left text-muted-foreground">Predictions</caption>
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Market</th>
          <th className={th}>Outcome</th>
          <th className={th}>Shares</th>
          <th className={th}>Avg price</th>
          <th className={th}>Mark</th>
          <th className={th}>Value</th>
          <th className={th}>uPnL</th>
          <th className={th}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => (
          <tr key={r.key} className="hover:bg-panel-2/50">
            <td className={cn(td, "max-w-64 truncate font-medium")} title={marketName(r)}>
              {marketName(r)}
            </td>
            <td className={td}>
              <Pill positive={r.side === "yes"}>{sideLabel(r)}</Pill>
            </td>
            <td className={cn(td, num)}>{formatNumber(r.size, 0)}</td>
            <td className={cn(td, num)}>{formatCents(r.entry)}</td>
            <td className={cn(td, num)}>{formatCents(r.mark)}</td>
            <td className={cn(td, num)}>{formatUsd(r.equityUsd)}</td>
            <td className={td}>
              <Pnl value={r.uPnl} pct={pnlPct(r)} />
            </td>
            <td className={cn(td, "text-right")}>
              {r.claimable ? r.positionPubkey && <ClaimButton row={r} /> : <CloseButton row={r} onClose={onClose} />}
            </td>
          </tr>
        ))}
      </tbody>
      <tfoot className="border-t border-line">
        <tr>
          <th scope="row" colSpan={5} className={cn(th, "font-medium")}>
            Total
          </th>
          <td className={cn(td, num)}>{formatUsd(totalValue)}</td>
          <td className={td}>
            <Pnl value={totalPnl} />
          </td>
          <td className={td} />
        </tr>
      </tfoot>
    </table>
  );
}

/** Market order that flattens the row: reduce-only opposite side (perps) or sell the held outcome (predictions). */
function closeOrder(row: Row): OrderRequest {
  const lot = marketById(`${row.venue}:${row.symbol}`)?.lot;
  const isPrediction = row.kind === "prediction";
  return {
    clientId: crypto.randomUUID(),
    symbol: row.symbol,
    side: isPrediction || row.side === "long" ? "sell" : "buy",
    outcome: isPrediction ? row.side : undefined,
    kind: { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS },
    size: { unit: "base", value: decimal(row.size, stepDecimals(lot, 6)) },
    reduceOnly: !isPrediction,
  };
}

function reportClose(row: Row, reason: string, result: OrderResult) {
  const price = result.avgPrice ?? row.mark;
  const at = row.kind === "prediction" ? formatCents(price) : formatNumber(price, priceDecimals(row));
  const o = orderOutcome(result, reason, row.size, at);
  toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
}

/** Venue never confirmed: close may have landed. Sticky until user asks orderStatus; never auto-retried. */
function checkClose(row: Row, reason: string, clientId: string) {
  toast.warning(`${reason}: not confirmed. Check before closing again.`, {
    duration: Infinity,
    action: {
      label: "Check",
      onClick: async () => {
        try {
          const result = await source.orderStatus(row.venue, clientId);
          if (result === null) toast.error(`${reason} didn't go through. Nothing was filled.`);
          else reportClose(row, reason, result);
        } catch (e) {
          const err = toErrorDto(e);
          if (err.kind !== "unknown") toast.error(`Couldn't check the order: ${err.message}`);
          checkClose(row, reason, clientId);
        }
      },
    },
  });
}

function CloseDialog({ row, onDone }: { row: Row | null; onDone: () => void }) {
  const [pending, setPending] = useState(false);

  const confirm = async () => {
    if (!row || pending) return;
    const reason = closeReason(row);
    if (!(await authorize(reason))) {
      toast.info("Close cancelled");
      return onDone();
    }
    setPending(true);
    const order = closeOrder(row);
    try {
      reportClose(row, reason, await source.placeOrder(row.venue, order));
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") checkClose(row, reason, order.clientId);
      else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
    } finally {
      setPending(false);
      onDone();
    }
  };

  return (
    <Dialog open={row !== null} onOpenChange={(open) => !open && !pending && onDone()}>
      <DialogContent showCloseButton={!pending}>
        <DialogHeader>
          <DialogTitle>{row?.kind === "prediction" ? "Sell position" : "Close position"}</DialogTitle>
          <DialogDescription>Market close at the current mark. Touch ID required.</DialogDescription>
        </DialogHeader>
        {row && (
          <dl className="grid grid-cols-2 gap-y-1.5 text-[12px]">
            <dt className="text-muted-foreground">Market</dt>
            <dd className="flex items-center justify-end gap-1.5 text-right">
              <VenueLogo venue={row.venue} /> {marketName(row)}
            </dd>
            <dt className="text-muted-foreground">Side</dt>
            <dd className="text-right">
              <Pill positive={row.side === "long" || row.side === "yes"}>{sideLabel(row)}</Pill>
            </dd>
            <dt className="text-muted-foreground">{row.kind === "prediction" ? "Shares" : "Size"}</dt>
            <dd className={cn(num, "text-right")}>{sizeText(row.size)}</dd>
            <dt className="text-muted-foreground">Est. realized PnL</dt>
            <dd className="text-right">
              <Pnl value={row.uPnl} />
            </dd>
          </dl>
        )}
        <DialogFooter>
          <Button variant="secondary" disabled={pending} onClick={onDone}>
            Cancel
          </Button>
          <Button variant="destructive" disabled={pending} onClick={confirm}>
            {pending && <IconLoader2 className="animate-spin" aria-hidden />}
            {pending ? "Closing…" : row?.kind === "prediction" ? "Sell" : "Close"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  return (
    <div className="flex items-center justify-between text-[12px]">
      <Label htmlFor="positions-group">Group by venue</Label>
      <Switch id="positions-group" checked={config.groupByVenue} onCheckedChange={(groupByVenue) => onChange({ ...config, groupByVenue })} />
    </div>
  );
}

const positions: WidgetModule<Config> = {
  type: "positions",
  title: "Positions",
  group: "Account",
  usesMarket: false,
  defaultConfig: { groupByVenue: false },
  defaultSize: { w: 8, h: 6 },
  minSize: { w: 4, h: 4 },
  Settings,
  View: ({ config }) => (
    <WalletGate action="see positions">
      <FeedGate venues={ALL_VENUES} partial>
        <Positions groupByVenue={config.groupByVenue} />
      </FeedGate>
    </WalletGate>
  ),
};

export default positions;
