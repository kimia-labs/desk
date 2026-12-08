import { useRef, useState } from "react";
import { toast } from "sonner";
import { IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { source, toErrorDto } from "@/data/source";
import { tickerSub, useSubs } from "@/data/connect";
import { formatNumber, formatUsd } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { authorize } from "@/lib/touchId";
import { LEVERAGES, needsReview, orderOutcome, stepDecimals } from "@/lib/trading";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type ErrorDto, type Market, type OrderResult } from "@/model";
import { useAccount } from "@/store/account";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { AmountField, NumberField, Segmented } from "@/widgets/order-ticket/fields";
import { tpslReviewRows } from "@/widgets/order-ticket/TpslSection";
import { EMPTY_BRACKET, bracketError, bracketLegs, bracketQuote, buildBracket, type BracketDraft, type EntryType } from "./complexOrders";

/** In flight = one order at a time. "checking": venue never confirmed; locked until orderStatus settles it, never re-sent. */
type Flight = { clientId: string; phase: "sending" | "checking"; describe: string; requested: number };

const RATE_LIMIT_FALLBACK_MS = 5_000;
const SIDES = [
  { value: "long", label: "Long" },
  { value: "short", label: "Short" },
];
const ENTRY_TYPES = [
  { value: "market", label: "Market" },
  { value: "limit", label: "Limit" },
];

export function BracketForm({ id, market }: { id: string; market: Market }) {
  useSubs([tickerSub(market), { type: "book", venue: market.venue, symbol: market.symbol, depth: 1 }]);
  const wallet = useAccount((s) => s.wallet);
  const availableUsd = useAccount((s) => s.desk?.venues.find((v) => v.venue === market.venue)?.availableUsd);
  const feed = useMarket((s) => s.feeds[market.venue]);
  const last = useMarket((s) => s.tickers[market.id]?.last ?? 0);
  const book = useMarket((s) => s.books[market.id]);
  const gate = useUi((s) => s.venueGates[market.venue]);
  const confirmOrders = useSettings((s) => s.confirmOrders);
  const largeOrderPct = useSettings((s) => s.largeOrderPct);

  const [draft, setDraft] = useState<BracketDraft>(EMPTY_BRACKET);
  const [review, setReview] = useState<{ pct?: number } | null>(null);
  const [flight, setFlight] = useState<Flight | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const busy = useRef(false);
  const patch = (p: Partial<BracketDraft>) => setDraft((d) => ({ ...d, ...p }));

  const isLong = draft.side === "long";
  const priceDecimals = stepDecimals(market.tick, market.decimals);
  const takerTop = isLong ? book?.asks[0]?.price : book?.bids[0]?.price;
  const ctx = { market, marketPrice: takerTop ?? last, availableUsd };
  const quote = bracketQuote(draft, ctx);
  const label = `Bracket ${isLong ? "Long" : "Short"}${quote.size > 0 ? ` ${formatNumber(quote.size, 4)}` : ""} ${market.symbol}`;
  const describe = `${label} ${market.name} on ${VENUE_LABEL[market.venue]}`;
  const reason = accountBlock() ?? bracketError(draft, ctx);
  const rows: [string, string][] = [
    [draft.entryType === "limit" ? "Entry" : "Est. entry", quote.entry > 0 ? formatNumber(quote.entry, market.decimals) : "—"],
    ...tpslReviewRows(bracketLegs(draft), market.decimals),
    ["Fee", formatUsd(quote.fee)],
    ["Margin req.", formatUsd(quote.margin)],
  ];

  function accountBlock(): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (market.isolatedOnly) return "Isolated-margin market, not supported yet";
    if (feed.status !== "live") return `${VENUE_LABEL[market.venue]} not connected`;
    if (gate === "geo_blocked") return "Not available in your region";
    if (gate) return `Set up ${VENUE_LABEL[market.venue]} in the Order ticket first`;
    return null;
  }

  const settle = () => {
    setFlight(null);
    busy.current = false;
  };

  function submit() {
    if (busy.current || flight || reason) return;
    const r = needsReview({ kind: "perp", notional: quote.notional, leverage: draft.leverage, reduceOnly: false }, availableUsd, { confirmOrders, largeOrderPct });
    if (r.review) return setReview({ pct: r.pct });
    void execute();
  }

  async function execute() {
    if (busy.current || reason) return;
    busy.current = true;
    setReview(null);
    if (!(await authorize(describe))) {
      busy.current = false;
      return void toast.info("Touch ID cancelled");
    }
    const order = buildBracket(draft, ctx, crypto.randomUUID());
    const sent: Flight = { clientId: order.clientId, phase: "sending", describe, requested: quote.size };
    setFlight(sent);
    try {
      report(await source.placeOrder(market.venue, order), sent);
      settle();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") return setFlight({ ...sent, phase: "checking" });
      settle();
      onError(err);
    }
  }

  /** Manual only: ask the venue what became of the unconfirmed order. */
  async function refresh() {
    if (!flight || refreshing) return;
    setRefreshing(true);
    try {
      const result = await source.orderStatus(market.venue, flight.clientId);
      if (result === null) toast.error(`Order didn't go through: ${flight.describe}. Nothing was filled.`);
      else report(result, flight);
      settle();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind !== "unknown") toast.error(`Couldn't check the order: ${err.message}`);
    } finally {
      setRefreshing(false);
    }
  }

  function report(result: OrderResult, f: Flight) {
    const at = formatNumber(result.avgPrice ?? quote.entry, market.decimals);
    const o = orderOutcome(result, f.describe, f.requested, at);
    toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
    if (o.level !== "error") patch({ takeProfit: "", stopLoss: "" });
    if (result.status === "filled" || result.status === "partially_filled") playFill();
  }

  function onError(err: ErrorDto) {
    const venue = VENUE_LABEL[market.venue];
    switch (err.kind) {
      case "geo_blocked":
        useUi.getState().setVenueGate(market.venue, "geo_blocked");
        return toast.error(`${venue}: not available in your region`);
      case "not_onboarded":
        useUi.getState().setVenueGate(market.venue, "not_onboarded");
        return toast.info(err.message);
      case "rate_limited":
        return toast.warning(`${venue} is busy. Try again in ${Math.ceil((err.retryAfterMs ?? RATE_LIMIT_FALLBACK_MS) / 1000)}s.`);
      case "signer":
        return toast.info("Touch ID cancelled");
      default:
        return toast.error(`Bracket failed: ${err.message}`, { duration: Infinity });
    }
  }

  return (
    <div className="flex flex-col gap-3">
      <Segmented label="Side" value={draft.side} onChange={(v) => patch({ side: v as BracketDraft["side"] })} items={SIDES} />
      <Segmented label="Entry type" value={draft.entryType} onChange={(v) => patch({ entryType: v as EntryType })} items={ENTRY_TYPES} />
      {draft.entryType === "limit" && (
        <AmountField
          id={`${id}-limit`}
          label="Limit price"
          value={draft.limitPrice}
          placeholder={last ? formatNumber(last, market.decimals) : "0"}
          onChange={(limitPrice) => patch({ limitPrice })}
          step={market.tick}
          decimals={priceDecimals}
          suffix={<span className="text-muted-foreground">USD</span>}
        />
      )}
      <AmountField
        id={`${id}-size`}
        label="Size"
        aside={availableUsd === undefined ? undefined : `Available ${formatUsd(availableUsd)}`}
        value={draft.size}
        placeholder="0"
        onChange={(size) => patch({ size })}
        step={market.lot ?? market.tick}
        decimals={market.lot ? stepDecimals(market.lot, 0) : undefined}
        suffix={<span className="text-muted-foreground">{market.symbol}</span>}
      />
      <div className="flex items-center gap-2">
        <Label htmlFor={`${id}-lev`} className="text-[12px] font-normal text-muted-foreground">
          Leverage
        </Label>
        <Select value={String(draft.leverage)} onValueChange={(v) => patch({ leverage: Number(v) })}>
          <SelectTrigger id={`${id}-lev`} size="sm" className="font-mono">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {LEVERAGES.map((l) => (
              <SelectItem key={l} value={String(l)} className="font-mono">
                {l}x
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <NumberField id={`${id}-tp`} label="Take profit" placeholder="Trigger price" decimals={priceDecimals} value={draft.takeProfit} onChange={(takeProfit) => patch({ takeProfit })} />
        <NumberField id={`${id}-sl`} label="Stop loss" placeholder="Trigger price" decimals={priceDecimals} value={draft.stopLoss} onChange={(stopLoss) => patch({ stopLoss })} />
      </div>
      <SummaryRows rows={rows} />
      {flight?.phase === "checking" && <CheckingStatus refreshing={refreshing} onRefresh={refresh} />}
      <Button
        onClick={submit}
        disabled={reason !== null || flight !== null}
        title={reason ?? undefined}
        className={cn(
          "h-11 w-full rounded-control text-[13px] font-semibold disabled:opacity-100",
          reason || flight ? "bg-panel-2 text-muted-foreground" : isLong ? "skeuo bg-pos text-neutral-950 hover:bg-pos/90" : "skeuo bg-neg text-neutral-950 hover:bg-neg/90",
        )}
      >
        {flight ? <IconLoader2 className="animate-spin" aria-hidden /> : null}
        {flight ? (flight.phase === "sending" ? "Submitting…" : "Waiting for the venue") : (reason ?? label)}
      </Button>
      <ReviewDialog open={review !== null} pct={review?.pct} describe={describe} rows={[["Leverage", `${draft.leverage}x`], ...rows]} confirmLabel={label} onCancel={() => setReview(null)} onConfirm={() => void execute()} />
    </div>
  );
}

function SummaryRows({ rows }: { rows: [string, string][] }) {
  return (
    <dl className="flex flex-col gap-1.5 rounded-control bg-background/40 p-3">
      {rows.map(([k, v]) => (
        <div key={k} className="flex items-baseline justify-between">
          <dt className="text-muted-foreground">{k}</dt>
          <dd className="font-mono tabular-nums">{v}</dd>
        </div>
      ))}
    </dl>
  );
}

function CheckingStatus({ refreshing, onRefresh }: { refreshing: boolean; onRefresh: () => void }) {
  return (
    <div role="status" className="flex items-center justify-between gap-2 rounded-control bg-warn/10 px-3 py-2 text-warn">
      <span>Not confirmed yet. Don't place it again.</span>
      <Button size="xs" variant="secondary" disabled={refreshing} onClick={onRefresh}>
        {refreshing ? "Checking…" : "Check"}
      </Button>
    </div>
  );
}

function ReviewDialog(p: {
  open: boolean;
  pct?: number;
  describe: string;
  rows: [string, string][];
  confirmLabel: string;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const confirmRef = useRef<HTMLButtonElement>(null);
  return (
    <Dialog open={p.open} onOpenChange={(isOpen) => (isOpen ? null : p.onCancel())}>
      <DialogContent
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          confirmRef.current?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle>Review bracket</DialogTitle>
          <DialogDescription>{p.describe}</DialogDescription>
        </DialogHeader>
        {p.pct === undefined ? null : (
          <p className="text-[12px]">
            This order uses <span className="font-mono text-warn tabular-nums">{Math.round(p.pct)}%</span> of your available balance.
          </p>
        )}
        <SummaryRows rows={p.rows} />
        <DialogFooter>
          <Button variant="secondary" onClick={p.onCancel}>
            Cancel
          </Button>
          <Button ref={confirmRef} onClick={p.onConfirm}>
            Confirm {p.confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
