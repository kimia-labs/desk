import { useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { CoinIcon } from "@/components/market";
import { Button } from "@/components/ui/button";
import { tickerSub, useSubs } from "@/data/connect";
import { source, toErrorDto } from "@/data/source";
import { feeOf } from "@/lib/pairs";
import { formatNumber, formatUsd } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { DEFAULT_LOT, floorToStep, needsReview, priceWarning, stepDecimals } from "@/lib/trading";
import { iconOf, pairOf } from "@/lib/venueSpot";
import { VENUE_LABEL, type Market, type OrderSide } from "@/model";
import { useAccount } from "@/store/account";
import { announce, checkFlight, holdUnconfirmed, lock, lockKey, setFlight, unlock, useFlights, type Flight } from "@/store/flights";
import { sendOrder } from "@/store/journal";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { AmountField, CheckField, NumberField, Segmented } from "./fields";
import { spending, spotError, spotOrder, spotPrice, spotTwap, type SpotDraft } from "./venueSpotOrder";

const SIDES = [
  { value: "buy", label: "Buy" },
  { value: "sell", label: "Sell" },
];
const TYPES = [
  { value: "market", label: "Market" },
  { value: "limit", label: "Limit" },
  { value: "twap", label: "TWAP" },
];
const PCTS = [25, 50, 75, 100];
const EMPTY: SpotDraft = { side: "buy", type: "market", size: "", limit: "", minutes: "30", randomize: false };

/** Coins on a venue's own spot book (Hyperliquid): no leverage, reduce-only, TP/SL or liquidation. */
export function VenueSpotTicket({ id, market }: { id: string; market: Market }) {
  useSubs([tickerSub(market), { type: "book", venue: market.venue, symbol: market.symbol, depth: 1 }]);
  const [draft, setDraft] = useState(EMPTY);
  const [review, setReview] = useState<string | null>(null);
  const patch = (p: Partial<SpotDraft>) => setDraft((d) => ({ ...d, ...p }));
  const wallet = useAccount((s) => s.wallet);
  const balances = useAccount((s) => s.desk?.venues.find((v) => v.venue === market.venue)?.balances);
  const book = useMarket((s) => s.books[market.id]);
  const last = useMarket((s) => s.tickers[market.id]?.last ?? 0);
  const isLive = useMarket((s) => s.feeds[market.venue].status === "live");
  const key = lockKey(id, wallet.pubkey);
  const held = useFlights((s) => s.locks[key]);

  const venue = VENUE_LABEL[market.venue];
  const { base, quote } = pairOf(market);
  const isBuy = draft.side === "buy";
  const taker = (isBuy ? book?.asks[0]?.price : book?.bids[0]?.price) ?? last;
  const ctx = { market, taker, balances };
  const price = spotPrice(draft, ctx);
  const size = Number(draft.size) || 0;
  const { token, free } = spending(draft.side, ctx);
  const lot = market.lot ?? DEFAULT_LOT;
  const verb = `${draft.type === "twap" ? "TWAP " : ""}${isBuy ? "Buy" : "Sell"}`;
  const label = `${verb}${size > 0 ? ` ${draft.size}` : ""} ${base}`;
  const describe = `${label} on ${venue} spot`;
  const reason = blockReason() ?? spotError(draft, ctx);

  function blockReason(): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (market.venue === "hyperliquid" && !wallet.hyperliquid) return "Link Hyperliquid in Settings";
    return isLive ? null : `${venue} not connected`;
  }

  const setPct = (pct: number) => {
    if (!free || !(price > 0)) return;
    patch({ size: String(floorToStep(((isBuy ? free / price : free) * pct) / 100, lot)) });
  };

  function submit() {
    if (held || reason) return;
    const note = draft.type === "limit" ? priceWarning({ side: draft.side, price, market: taker }) : null;
    // a sell only turns a coin back into dollars, so its size is no stake
    const guard = needsReview({ kind: "prediction", amountUsd: isBuy ? size * price : 0 }, free, useSettings.getState());
    if (!guard.review && !note) return void execute();
    setReview([note && `Check the price. ${note}`, guard.pct && `Uses ${Math.round(guard.pct)}% of your ${token}`, `${describe}, about ${formatUsd(size * price)}`].filter(Boolean).join(". "));
  }

  async function execute() {
    if (reason || !lock(key)) return;
    const flight: Flight = {
      clientId: crypto.randomUUID(), venue: market.venue, phase: "sending", since: Date.now(), describe, label, requested: size, price,
      formatPrice: (p) => `$${formatNumber(p, market.decimals)}`,
      onLanded: () => patch({ size: "" }),
    };
    if (!(await authorize(describe).catch(() => false))) {
      unlock(key);
      return void toast.info("Touch ID cancelled");
    }
    setFlight(key, flight);
    try {
      if (draft.type === "twap") {
        await source.venueTwapStart(market.venue, spotTwap(draft, market));
        toast.success(`Started ${describe}. ${venue} runs it, also with Desk closed. Track it in the Algos widget.`);
        patch({ size: "" });
      } else announce(await sendOrder(market.venue, spotOrder(draft, market, flight.clientId), "ticket"), flight);
      unlock(key);
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown" && draft.type !== "twap") return holdUnconfirmed(key, flight);
      unlock(key);
      if (err.kind === "unknown") {
        patch({ size: "" });
        toast.warning(`${describe}: not confirmed. Look for it in Algos before you start it again.`, { duration: Infinity });
      } else toast.error(`Rejected on ${venue}: ${err.message}`, { duration: Infinity });
    }
  }

  const isChecking = held?.flight?.phase === "checking";
  const usd = size * price;
  return (
    <div className="flex h-full scroll-pb-16 flex-col gap-3 overflow-y-auto p-3 pb-0 text-[12px]">
      <Segmented label="Side" value={draft.side} onChange={(v) => patch({ side: v as OrderSide, size: "" })} items={SIDES} />
      <Segmented label="Order type" value={draft.type} onChange={(v) => patch({ type: v as SpotDraft["type"] })} items={TYPES} />
      {draft.type === "limit" && (
        <AmountField
          id={`${id}-price`}
          label="Limit price"
          value={draft.limit}
          placeholder={last ? formatNumber(last, market.decimals) : "0"}
          onChange={(limit) => patch({ limit })}
          step={market.tick}
          decimals={stepDecimals(market.tick, market.decimals)}
          suffix={<span className="text-muted-foreground">{quote}</span>}
        />
      )}
      {draft.type === "twap" && (
        <>
          <p className="text-[11px] text-muted-foreground">{venue} runs it and keeps going when Desk is closed.</p>
          <div className="grid grid-cols-2 items-end gap-2">
            <NumberField id={`${id}-minutes`} label="Duration" decimals={0} value={draft.minutes} onChange={(minutes) => patch({ minutes })} suffix="min" />
            <CheckField id={`${id}-randomize`} label="Uneven timing" checked={draft.randomize} onChange={(randomize) => patch({ randomize })} />
          </div>
        </>
      )}
      <AmountField
        id={`${id}-size`}
        label="Size"
        aside={free === undefined ? undefined : `Available ${formatNumber(free, isBuy ? 2 : 4)} ${token}`}
        value={draft.size}
        placeholder="0"
        onChange={(value) => patch({ size: value })}
        step={lot}
        decimals={stepDecimals(lot, 6)}
        suffix={
          <span className="flex items-center gap-1 text-muted-foreground">
            <CoinIcon {...iconOf(market)} size={16} />
            {base}
          </span>
        }
        chips={PCTS.map((pct) => ({ label: pct === 100 ? "Max" : `${pct}%`, onClick: () => setPct(pct) }))}
      />
      <dl className="flex flex-col gap-1">
        {[
          [draft.type === "limit" ? "Price" : "Est. price", price > 0 ? formatNumber(price, market.decimals) : "—"],
          ["Order value", formatUsd(usd)],
          ["Fee", formatUsd(usd * feeOf(market))],
        ].map(([k, v]) => (
          <div key={k} className="flex items-baseline justify-between">
            <dt className="text-muted-foreground">{k}</dt>
            <dd className="tabular-nums">{v}</dd>
          </div>
        ))}
      </dl>
      <div className="sticky bottom-0 z-10 -mx-3 mt-auto flex flex-col gap-2 border-t border-line bg-panel p-3">
        {isChecking && (
          <div role="status" className="flex items-center justify-between gap-2 rounded-control bg-warn/10 px-3 py-2 text-warn">
            Not confirmed. Don't place it again.
            <Button size="xs" variant="secondary" disabled={held.isChecking} onClick={() => void checkFlight(key)}>
              Check
            </Button>
          </div>
        )}
        <Button size="cta" disabled={!!held || reason !== null} onClick={submit}>
          {held ? (isChecking ? "Waiting for the venue" : "Submitting…") : (reason ?? label)}
        </Button>
      </div>
      <ConfirmDialog open={review !== null} onOpenChange={(open) => !open && setReview(null)} title="Review order" description={review ?? ""} confirmLabel={label} onConfirm={() => void execute()} />
    </div>
  );
}
