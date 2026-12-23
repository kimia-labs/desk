import { useRef, useState } from "react";
import { toast } from "sonner";
import { IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { toErrorDto } from "@/data/source";
import { tickerSub, useSubs } from "@/data/connect";
import { formatNumber, formatUsd } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { availableFor, needsReview, stepDecimals } from "@/lib/trading";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type ErrorDto, type Market } from "@/model";
import { useAccount, usePositions } from "@/store/account";
import { announce, checkFlight, holdUnconfirmed, isLocked, lock, lockKey, setFlight, unlock, useFlights, type Flight } from "@/store/flights";
import { sendOrder } from "@/store/journal";
import { useMarginMode } from "@/store/marginMode";
import { useMarket } from "@/store/market";
import { LeverageNotes, LeverageSetting, LeverageWarning } from "@/widgets/order-ticket/LeverageField";
import { leverageChanges, leverageText, ticketLeverage, useVenueLeverage, type LeveragePick } from "@/widgets/order-ticket/leverage";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { AmountField, NumberField, Segmented } from "@/widgets/order-ticket/fields";
import { liqAfter } from "@/widgets/order-ticket/liq";
import { tpslReviewRows } from "@/widgets/order-ticket/TpslSection";
import { EMPTY_BRACKET, bracketError, bracketLabel, bracketLegs, bracketPriceNote, bracketQuote, buildBracket, carryBracket, describeBracket, priceDecimals, type BracketDraft, type EntryType } from "./complexOrders";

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
  const availableUsd = useAccount((s) => availableFor(s.desk?.venues.find((v) => v.venue === market.venue), market.symbol));
  const feed = useMarket((s) => s.feeds[market.venue]);
  const last = useMarket((s) => s.tickers[market.id]?.last ?? 0);
  const book = useMarket((s) => s.books[market.id]);
  const gate = useUi((s) => s.venueGates[market.venue]);
  const confirmOrders = useSettings((s) => s.confirmOrders);
  const largeOrderPct = useSettings((s) => s.largeOrderPct);

  const [draft, setDraft] = useState<BracketDraft>(EMPTY_BRACKET);
  const [review, setReview] = useState<{ pct?: number } | null>(null);
  const [shownMarket, setShownMarket] = useState(market);
  if (shownMarket.id !== market.id) {
    setShownMarket(market);
    setDraft(carryBracket(shownMarket, market, draft));
    setReview(null);
  }
  // in the store, so an order stays locked through a board, tab or market switch
  const key = lockKey(`${id}:bracket`, wallet.pubkey);
  const held = useFlights((s) => s.locks[key]);
  const isChecking = held?.flight?.phase === "checking";
  const [pick, setPick] = useState<LeveragePick>();
  const patch = (p: Partial<BracketDraft>) => setDraft((d) => ({ ...d, ...p }));

  const isLong = draft.side === "long";
  const decimals = priceDecimals(market);
  const takerTop = isLong ? book?.asks[0]?.price : book?.bids[0]?.price;
  // the ticket's rules: the venue's leverage stands until the trader picks one here
  const venueLeverage = useVenueLeverage(market, wallet.kind === "key", held === undefined);
  useMarginMode([market], wallet.kind === "key");
  const lev = ticketLeverage(market, venueLeverage, pick?.marketId === market.id ? pick.value : undefined, false);
  const leverageLines = leverageChanges([market], market, usePositions(), venueLeverage, lev.toSend);
  const ctx = { market, marketPrice: takerTop ?? last, availableUsd, leverage: lev };
  const quote = bracketQuote(draft, ctx);
  const label = bracketLabel(draft, market);
  const describe = describeBracket(draft, ctx);
  const priceNote = bracketPriceNote(draft, ctx, liqAfter(market, draft.side, quote.size, quote.entry, quote.fee, lev.isKnown ? lev.value : undefined));
  const reason = accountBlock() ?? bracketError(draft, ctx);
  const rows: [string, string][] = [
    [draft.entryType === "limit" ? "Entry" : "Est. entry", quote.entry > 0 ? formatNumber(quote.entry, draft.entryType === "limit" ? decimals : market.decimals) : "—"],
    ...tpslReviewRows(bracketLegs(draft), decimals),
    ["Fee", formatUsd(quote.fee)],
    ["Margin req.", formatUsd(quote.margin)],
  ];

  function accountBlock(): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (feed.status !== "live") return `${VENUE_LABEL[market.venue]} not connected`;
    if (gate === "geo_blocked") return "Not available in your region";
    if (gate) return `Set up ${VENUE_LABEL[market.venue]} in the Order ticket first`;
    return null;
  }

  function submit() {
    if (isLocked(key) || reason) return;
    const r = needsReview({ kind: "perp", notional: quote.notional, leverage: lev.value, reduceOnly: false }, availableUsd, { confirmOrders, largeOrderPct });
    if (r.review || priceNote) return setReview({ pct: r.pct });
    void execute();
  }

  async function execute() {
    if (reason || !lock(key)) return;
    setReview(null);
    if (!(await authorize(describe).catch(() => false))) {
      unlock(key);
      return void toast.info("Touch ID cancelled");
    }
    const order = buildBracket(draft, ctx, crypto.randomUUID());
    const sent: Flight = {
      clientId: order.clientId,
      venue: market.venue,
      phase: "sending",
      since: Date.now(),
      describe,
      label,
      requested: quote.size,
      price: quote.entry,
      formatPrice: (p) => formatNumber(p, market.decimals),
      // a second click must not send it again; what was typed since then stays
      onLanded: () => setDraft((now) => (now === draft ? { ...now, size: "", takeProfit: "", stopLoss: "" } : now)),
    };
    setFlight(key, sent);
    try {
      announce(await sendOrder(market.venue, order, "ticket"), sent);
      unlock(key);
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") return holdUnconfirmed(key, sent);
      unlock(key);
      onError(err);
    }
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
          decimals={decimals}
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
      <LeverageSetting id={id} market={market} lev={lev} hasKey={wallet.kind === "key"} onPick={setPick} />
      <LeverageNotes market={market} lines={leverageLines} />
      <div className="grid grid-cols-2 gap-2">
        <NumberField id={`${id}-tp`} label="Take profit" placeholder="Trigger price" decimals={decimals} value={draft.takeProfit} onChange={(takeProfit) => patch({ takeProfit })} />
        <NumberField id={`${id}-sl`} label="Stop loss" placeholder="Trigger price" decimals={decimals} value={draft.stopLoss} onChange={(stopLoss) => patch({ stopLoss })} />
      </div>
      {market.venue === "hyperliquid" && draft.entryType === "limit" && <p className="text-[11px] text-warn">TP / SL start once the whole order fills</p>}
      <SummaryRows rows={rows} />
      {isChecking && <CheckingStatus refreshing={held.isChecking} onRefresh={() => void checkFlight(key)} />}
      <Button
        onClick={submit}
        disabled={reason !== null || held !== undefined}
        title={reason ?? undefined}
        size="cta"
        className={reason || held ? "bg-fill-strong text-muted-foreground disabled:opacity-100" : cn("text-neutral-950", isLong ? "bg-pos" : "bg-neg")}
      >
        {held ? <IconLoader2 className="animate-spin" aria-hidden /> : null}
        {held ? (isChecking ? "Waiting for the venue" : "Submitting…") : (reason ?? label)}
      </Button>
      <ReviewDialog open={review !== null} pct={review?.pct} priceNote={priceNote} describe={describe} rows={[["Leverage", leverageText([market], market, lev)], ...rows]} leverageLines={leverageLines} confirmLabel={label} onCancel={() => setReview(null)} onConfirm={() => void execute()} />
    </div>
  );
}

function SummaryRows({ rows }: { rows: [string, string][] }) {
  return (
    <dl className="flex flex-col gap-1.5 rounded-control bg-background/40 p-3">
      {rows.map(([k, v]) => (
        <div key={k} className="flex items-baseline justify-between">
          <dt className="text-muted-foreground">{k}</dt>
          <dd className="tabular-nums">{v}</dd>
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
  priceNote: string | null;
  leverageLines: string[];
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
          // an odd price: focus starts on Cancel, so Enter doesn't send it
          if (p.priceNote) return;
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
            This order uses <span className="tabular-nums text-warn">{Math.round(p.pct)}%</span> of your available balance.
          </p>
        )}
        {p.priceNote && (
          <p role="alert" className="text-[12px] text-warn">
            {p.priceNote}. Check it before you send.
          </p>
        )}
        <SummaryRows rows={p.rows} />
        <LeverageWarning lines={p.leverageLines} />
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
