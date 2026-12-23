import { TokenIcon } from "@/components/TokenIcon";
import { CoinGeckoCredit, OwnAddressNote } from "@/components/CoinGecko";
import { Fragment, useRef, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { IconLoader2 } from "@tabler/icons-react";
import { MarketName } from "@/components/MarketName";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { CoinIcon, VenueLogo } from "@/components/market";
import { FeedGate, WalletGate, WidgetEmpty, cgErrorCopy } from "@/board/WidgetStates";
import { OrdersTable } from "@/components/OrdersTable";
import { formatCents, formatNumber, formatPct, formatSignedUsd, formatUsd } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { asksFirst, closePosition } from "@/lib/tradeActions";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Position, type Venue, type WalletHoldings } from "@/model";
import { source, toErrorDto } from "@/data/source";
import { requestPanic } from "@/shell/PanicMenu";
import { useAccount, usePositions } from "@/store/account";
import { VENUES as ALL_VENUES, marketById } from "@/store/market";
import { isHeld } from "@/lib/pairs";
import { useWidgetLink, type LinkColor } from "@/store/boards";
import { usePairs } from "@/store/pairs";
import { AlgoList, useAlgoList } from "@/widgets/algos";
import { isActive } from "@/widgets/algos/algoView";
import { NetExposure } from "@/widgets/positions/NetExposure";
import { onRowClick, openMarket } from "@/widgets/positions/openMarket";
import { PairsSection } from "@/widgets/positions/PairsSection";
import { PerpActions } from "@/widgets/positions/PerpActions";
import { liqDistance, roe, splitPositions } from "@/widgets/positions/positionMath";
import { TpslCell } from "@/widgets/positions/TpslCell";
import { MODE_LABEL } from "@/widgets/order-ticket/MarginModeField";
import type { WidgetModule } from "@/widgets/types";

type Config = { groupByVenue: boolean };

/** Position plus a stable key (desk snapshots are replaced every tick, so no object identity). */
type Row = Position & { key: string };

const HOLDINGS_POLL_MS = 300_000;

const rowKey = (p: Position) => `${p.venue}:${p.symbol}:${p.side}`;
const marketName = (p: Position) => marketById(`${p.venue}:${p.symbol}`)?.name ?? p.symbol;
const priceDecimals = (p: Position) => marketById(`${p.venue}:${p.symbol}`)?.decimals ?? 2;
const sizeText = (size: number) => formatNumber(size, size < 1 ? 4 : 2);
const sideLabel = (p: Position) => p.side[0].toUpperCase() + p.side.slice(1);
const costBasis = (p: Position) => (p.kind === "prediction" ? p.entry * p.size : p.margin);
const pnlPct = (p: Position) => (costBasis(p) > 0 ? p.uPnl / costBasis(p) : 0);

/** Focuses the first Order ticket on the board, where B / S pick the side. */
const OPEN_TICKET_ACTION = {
  label: "Open ticket (B/S)",
  onClick: () => {
    const ticket = document.querySelector<HTMLElement>('[aria-label^="Order ticket"]');
    if (ticket) return ticket.focus();
    toast.info("Add an Order ticket widget to trade");
  },
};

function closeReason(p: Position) {
  if (p.kind === "prediction") return `Sell ${sizeText(p.size)} ${sideLabel(p)} · ${marketName(p)}`;
  return `Close ${marketName(p)} ${p.side}`;
}

type Tab = "positions" | "orders" | "algos";

function Positions({ groupByVenue, link }: Config & { link: LinkColor }) {
  const [tab, setTab] = useState<Tab>("positions");
  const positions = usePositions();
  const desk = useAccount((s) => s.desk);
  const orders = desk?.venues.flatMap((v) => v.openOrders) ?? [];
  const algos = useAlgoList();
  const tabs: { value: Tab; label: string; count: number }[] = [
    { value: "positions", label: "Positions", count: positions.length },
    { value: "orders", label: "Orders", count: orders.length },
    { value: "algos", label: "Algos", count: algos.list?.filter(isActive).length ?? 0 },
  ];
  return (
    <Tabs data-keep-clear value={tab} onValueChange={(v) => setTab(v as Tab)} className="h-full gap-0 text-[12px]">
      <div className="flex shrink-0 items-center gap-2 overflow-hidden px-3 pt-2">
        <TabsList variant="line" className="h-7">
          {tabs.map((t) => (
            <TabsTrigger key={t.value} value={t.value} className="px-2 text-[12px]">
              {t.label}
              {t.count > 0 && <span className="tabular-nums text-muted-foreground">{t.count}</span>}
            </TabsTrigger>
          ))}
        </TabsList>
        <PanicButtons />
      </div>
      <TabsContent value="positions" className="min-h-0">
        <PositionTables groupByVenue={groupByVenue} link={link} />
      </TabsContent>
      <TabsContent value="orders" className="min-h-0 text-[12px]">
        {orders.length === 0 ? <WidgetEmpty message="No open orders" /> : <div className="h-full overflow-auto p-3"><OrdersTable orders={orders} /></div>}
      </TabsContent>
      <TabsContent value="algos" className="min-h-0">
        <AlgoList {...algos} />
      </TabsContent>
    </Tabs>
  );
}

function PositionTables({ groupByVenue, link }: Config & { link: LinkColor }) {
  const positions = usePositions();
  const allPairs = usePairs((s) => s.pairs);
  const pairs = allPairs?.filter(isHeld) ?? [];
  const [closing, setClosing] = useState<string | null>(null);
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const holdings = usePoll(() => (pubkey ? source.walletHoldings(pubkey) : Promise.resolve(undefined)), HOLDINGS_POLL_MS, [pubkey]);
  const spot = holdings.data?.rows.filter((h) => h.valueUsd) ?? [];

  const rows: Row[] = positions.map((p) => ({ ...p, key: rowKey(p) }));
  const close = (r: Row) => (asksFirst(r) ? setClosing(r.key) : void closePosition(r));
  const closingRow = rows.find((r) => r.key === closing) ?? null;
  if (rows.length === 0 && pairs.length === 0 && spot.length === 0)
    return (
      <div className="flex h-full flex-col">
        <WidgetEmpty message="No positions" action={OPEN_TICKET_ACTION} />
        {pubkey && <OwnAddressNote className="p-2" />}
      </div>
    );

  const { perps, predictions } = splitPositions(rows);

  return (
    <div className="h-full overflow-auto p-3 text-[12px]">
      {pairs.length > 0 && <PairsSection pairs={pairs} />}
      {perps.length > 0 && <PerpTable rows={perps} groupByVenue={groupByVenue} link={link} onClose={close} />}
      {perps.length > 0 && <NetExposure />}
      {predictions.length > 0 && <PredictionTable rows={predictions} link={link} onClose={close} />}
      {spot.length > 0 && <SpotTable holdings={{ ...holdings.data!, rows: spot }} />}
      {holdings.error && holdings.error.code !== "coingecko_off" && <p className="mt-4 px-2 text-muted-foreground">Spot: {cgErrorCopy(holdings.error)}</p>}
      {pubkey && <OwnAddressNote className="px-2 pt-4" />}
      <CloseDialog row={closingRow} onDone={() => setClosing(null)} />
    </div>
  );
}

/** All venues: Positions spans every market. */
function PanicButtons() {
  return (
    <div className="ml-auto flex shrink-0 items-center gap-1.5">
      <Button size="xs" variant="ghost" aria-label="Cancel all orders (⌘⇧X)" onClick={() => void requestPanic("cancel")}>
        Cancel all
      </Button>
      <Button size="xs" variant="ghost" aria-label="Close all positions (⌘⇧F)" onClick={() => void requestPanic("close")}>
        Close all
      </Button>
    </div>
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
    <span className={cn(num, value >= 0 ? "text-pos" : "text-neg")}>
      {/* tiny positions: "-$0.00" hides both the sign's meaning and the amount */}
      {formatSignedUsd(value, value !== 0 && Math.abs(value) < 0.01 ? 4 : 2)}
      {pct !== undefined && <span className="ml-1 opacity-80">{formatPct(pct)}</span>}
    </span>
  );
}

const th = "px-2 py-1.5 text-left font-normal whitespace-nowrap text-muted-foreground";
/** Last column soaks up spare width so actions sit next to the data, not at the far edge. */
const actionsCol = "w-full";
/** Close stays on screen when the table is wider than the widget. */
const pinned = "sticky right-0 bg-panel";
const td = "px-2 py-1.5 whitespace-nowrap";
const num = "tabular-nums";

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
    <Button size="xs" disabled={pending} className="bg-pos text-neutral-950" aria-label={`Claim ${marketName(row)}`} onClick={claim}>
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

/** Signed return on margin, coloured by sign. */
function Roe({ value }: { value: number | null }) {
  if (value === null) return <span className={num}>—</span>;
  return <span className={cn(num, value >= 0 ? "text-pos" : "text-neg")}>{formatPct(value)}</span>;
}

function LiqDistance({ value }: { value: number | null }) {
  return <span className={num}>{value === null ? "—" : `${formatNumber(value * 100, 1)}%`}</span>;
}

const PERP_COLUMNS = ["Market", "Venue", "Side", "Size", "Entry", "Mark", "uPnL", "ROE", "TP", "SL", "Liq. price", "Liq. dist", "Margin"];

function PerpTable({ rows, groupByVenue, link, onClose }: { rows: Row[]; groupByVenue: boolean; link: LinkColor; onClose: (r: Row) => void }) {
  const totalPnl = rows.reduce((s, r) => s + r.uPnl, 0);
  const totalMargin = rows.reduce((s, r) => s + r.margin, 0);
  return (
    <table className="w-full" aria-label="Perps">
      <thead className="border-b border-line">
        <tr>
          {PERP_COLUMNS.map((column) => (
            <th key={column} className={th}>
              {column}
            </th>
          ))}
          <th className={cn(th, actionsCol)}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {groupRows(rows, groupByVenue).map(([venue, group]) => (
          <Fragment key={venue ?? "all"}>
            {venue && (
              <tr>
                <th colSpan={PERP_COLUMNS.length + 1} scope="colgroup" className="px-2 pt-2 pb-1 text-left font-medium text-muted-foreground">
                  {VENUE_LABEL[venue]}
                </th>
              </tr>
            )}
            {group.map((r) => (
              <tr key={r.key} onClick={onRowClick(r, link)} className="cursor-pointer hover:bg-panel-2/50">
                <td className={cn(td, "font-medium")}>
                  <button type="button" aria-label={`Open ${marketName(r)} in the linked widgets`} onClick={() => openMarket(r, link)} className="inline-flex items-center gap-1.5">
                    <CoinIcon symbol={r.symbol} size={16} /> {marketName(r)}
                  </button>
                </td>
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
                  <Pnl value={r.uPnl} />
                </td>
                <td className={td}>
                  <Roe value={roe(r)} />
                </td>
                <td className={td}>
                  <TpslCell position={r} leg="takeProfit" />
                </td>
                <td className={td}>
                  <TpslCell position={r} leg="stopLoss" />
                </td>
                {r.liqPx ? (
                  <>
                    <td className={cn(td, num)}>{formatNumber(r.liqPx, priceDecimals(r))}</td>
                    <td className={td}>
                      <LiqDistance value={liqDistance(r)} />
                    </td>
                  </>
                ) : (
                  // venues omit it when unreachable: collateral covers the position at any price
                  <td colSpan={2} className={cn(td, "text-muted-foreground")} title={r.marginMode === "isolated" ? "Its own margin covers this position at any price" : "Your collateral covers this position at any price"}>
                    None
                  </td>
                )}
                <td className={cn(td, num)}>
                  {formatUsd(r.margin)}
                  {r.marginMode && <span className="ml-1.5 text-[11px] text-muted-foreground">{MODE_LABEL[r.marginMode]}</span>}
                </td>
                <td className={cn(td, pinned)}>
                  <PerpActions position={r} link={link}>
                    <CloseButton row={r} onClose={onClose} />
                  </PerpActions>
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
          <td className={td}>
            <Roe value={roe({ uPnl: totalPnl, margin: totalMargin })} />
          </td>
          <td colSpan={4} className={td} />
          <td className={cn(td, num)}>{formatUsd(totalMargin)}</td>
          <td className={td} />
        </tr>
      </tfoot>
    </table>
  );
}

function PredictionTable({ rows, link, onClose }: { rows: Row[]; link: LinkColor; onClose: (r: Row) => void }) {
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
          <th className={cn(th, actionsCol)}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => (
          <tr key={r.key} onClick={onRowClick(r, link)} className="cursor-pointer hover:bg-panel-2/50">
            <td className={cn(td, "max-w-64 truncate font-medium")} title={marketName(r)}>
              <button type="button" className="max-w-full truncate" onClick={() => openMarket(r, link)}>
                {marketName(r)}
              </button>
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
            <td className={cn(td, pinned)}>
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

function SpotTable({ holdings }: { holdings: WalletHoldings }) {
  return (
    <table className="mt-4 w-full">
      <caption className="pb-1 text-left text-muted-foreground">
        Spot · wallet <CoinGeckoCredit />
      </caption>
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Token</th>
          <th className={th}>Amount</th>
          <th className={th}>Price</th>
          <th className={cn(th, actionsCol)}>Value</th>
        </tr>
      </thead>
      <tbody>
        {holdings.rows.map((h) => (
          <tr key={h.mint} className="hover:bg-panel-2/50">
            <td className={cn(td, "pr-4 font-medium whitespace-nowrap")} title={h.name}>
              <TokenIcon mint={h.mint} symbol={h.symbol} />
              {h.symbol}
            </td>
            <td className={cn(td, num)}>{sizeText(h.amount)}</td>
            <td className={cn(td, num)}>{h.priceUsd === undefined ? "—" : formatUsd(h.priceUsd, h.priceUsd < 0.01 ? 8 : 2)}</td>
            <td className={cn(td, num)}>{formatUsd(h.valueUsd ?? 0)}</td>
          </tr>
        ))}
      </tbody>
      {holdings.totalValueUsd !== undefined && (
        <tfoot className="border-t border-line">
          <tr>
            <th scope="row" colSpan={3} className={cn(th, "font-medium")}>
              Total
            </th>
            <td className={cn(td, num)}>{formatUsd(holdings.totalValueUsd)}</td>
          </tr>
        </tfoot>
      )}
    </table>
  );
}

function CloseDialog({ row, onDone }: { row: Row | null; onDone: () => void }) {
  const [pending, setPending] = useState(false);
  const confirmRef = useRef<HTMLButtonElement>(null);

  const confirm = async () => {
    if (!row || pending) return;
    setPending(true);
    try {
      await closePosition(row);
    } finally {
      setPending(false);
      onDone();
    }
  };

  return (
    <Dialog open={row !== null} onOpenChange={(open) => !open && !pending && onDone()}>
      <DialogContent
        showCloseButton={!pending}
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          confirmRef.current?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle>{row?.kind === "prediction" ? "Sell position" : "Close position"}</DialogTitle>
          <DialogDescription>Market close at the current mark.</DialogDescription>
        </DialogHeader>
        {row && (
          <dl className="grid grid-cols-2 gap-y-1.5 text-[12px]">
            <dt className="text-muted-foreground">Market</dt>
            <dd className="flex items-center justify-end gap-1.5 text-right">
              <MarketName venue={row.venue} symbol={row.symbol} />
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
          <Button ref={confirmRef} variant="destructive" disabled={pending} onClick={confirm}>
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
  group: "Your activity",
  usesMarket: false,
  defaultConfig: { groupByVenue: false },
  defaultSize: { w: 8, h: 6 },
  minSize: { w: 4, h: 4 },
  Settings,
  View: ({ id, config }) => (
    <WalletGate action="see positions">
      <FeedGate venues={ALL_VENUES} partial>
        <Positions groupByVenue={config.groupByVenue} link={useWidgetLink(id)} />
      </FeedGate>
    </WalletGate>
  ),
};

export default positions;
