import { useEffect, useEffectEvent, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { toast } from "sonner";
import { motion } from "motion/react";
import { IconArrowsExchange, IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { playFill } from "@/lib/sound";
import { WidgetEmpty } from "@/board/WidgetStates";
import { formatCents, formatNumber, formatUsd } from "@/lib/format";
import { isTyping } from "@/lib/hotkeys";
import { authorize } from "@/lib/touchId";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { BETA_CODE, PACIFICA_DEPOSIT_BLOCKED, PHOENIX_RENT_NOTE, activatePhoenix, approvePacificaKey } from "@/lib/venueSetup";
import { PacificaBetaCode } from "@/components/PacificaBetaCode";
import { VENUE_LABEL, type ErrorDto, type Market, type MarketRef, type OrderRequest, type OrderResult, type Side } from "@/model";
import {
  DEFAULT_SLIPPAGE_BPS,
  LEVERAGES,
  PREDICT_FEE,
  PREDICT_MIN_USD,
  TAKER_FEE,
  decimal,
  estLiq,
  findReducible,
  insufficient,
  marginFor,
  needsReview,
  orderOutcome,
  stepDecimals,
  validateTpsl,
  wireTpsl,
  type PerpSide,
} from "@/lib/trading";
import { source, toErrorDto } from "@/data/source";
import { tickerSub, useSubs } from "@/data/connect";
import { useAccount, usePositions } from "@/store/account";
import { useBoards, useWidgetLink, type LinkColor } from "@/store/boards";
import { findMarket, useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import type { WidgetModule } from "@/widgets/types";
import { RiskSizing } from "./RiskSizing";
import { EMPTY_TPSL, TpslSection, clearTpslLegs, resolveLegs, tpslReviewRows, type TpslLegs } from "./TpslSection";

type Config = { market?: MarketRef };

type Quote = {
  side: Side;
  price: number;
  size: number;
  /** what leaves the account: margin + fee (perps) or amount + fee (predictions) */
  cost: number;
  fee: number;
  /** button + Touch ID text, e.g. "Long 1.5 SOL" */
  label: string;
  rows: [string, string][];
};

type Flight = {
  clientId: string;
  venue: Market["venue"];
  phase: "sending" | "checking";
  since: number;
  /** captured at click: the toast describes what was sent, not the current inputs */
  describe: string;
  /** short "Long 1.5 SOL" for the fill toast */
  label: string;
  requested: number;
};

const STILL_CHECKING_MS = 10_000;
const SHIFT_STEP_MULTIPLIER = 10;
const ARROW_DIRECTION: Record<string, 1 | -1 | undefined> = { ArrowUp: 1, ArrowDown: -1 };
const DEFAULT_LOT = 0.01;
const SUBMIT_LONG = "skeuo bg-pos text-neutral-950 hover:bg-pos/90";
const SUBMIT_SHORT = "skeuo bg-neg text-neutral-950 hover:bg-neg/90";
const USD_STEP = 1;
const SIZE_PCT_CHIPS = [25, 50, 75, 100];
const trim = (n: number, decimals = 4) => String(Number(n.toFixed(decimals)));

function Ticket({ id, config, market }: { id: string; config: Config; market: Market }) {
  const isPrediction = market.kind === "prediction";
  const link = useWidgetLink(id);
  const wallet = useAccount((s) => s.wallet);
  const availableUsd = useAccount((s) => s.desk?.venues.find((v) => v.venue === market.venue)?.availableUsd);
  const available = availableUsd ?? 0;
  const positions = usePositions();
  useSubs([tickerSub(market), { type: "book", venue: market.venue, symbol: market.symbol, depth: 1 }]);
  const feed = useMarket((s) => s.feeds[market.venue]);
  const ticker = useMarket((s) => s.tickers[market.id]);
  const book = useMarket((s) => s.books[market.id]);
  const gate = useUi((s) => s.venueGates[market.venue]);
  const confirmOrders = useSettings((s) => s.confirmOrders);
  const largeOrderPct = useSettings((s) => s.largeOrderPct);
  const sizePresets = useSettings((s) => s.sizePresets);
  const now = useNow();

  const [isLong, setIsLong] = useState(true);
  const [orderType, setOrderType] = useState<"market" | "limit">("market");
  // limit price belongs to one market; switching market shows an empty field
  const [limit, setLimit] = useState({ marketId: "", value: "" });
  const [sizeInput, setSizeInput] = useState("");
  const [unit, setUnit] = useState<"base" | "usd">("base");
  const [leverage, setLeverage] = useState(5);
  const [reduceOnly, setReduceOnly] = useState(false);
  const [amountInput, setAmountInput] = useState("");
  const [tpsl, setTpsl] = useState(EMPTY_TPSL);
  // open review; pct set when the large-order guard opened it
  const [review, setReview] = useState<{ pct?: number } | null>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);
  // One order at a time. "checking" = venue never confirmed (ErrorDto unknown): it may have
  // landed, so the ticket stays locked until orderStatus settles it. Never auto-retried.
  const [flight, setFlight] = useState<Flight | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [busyUntil, setBusyUntil] = useState(0);
  const busy = useRef(false);
  // nonce of the hotkey order to submit once its size/side/type state has rendered
  const [hotkeySubmit, setHotkeySubmit] = useState(0);

  const applyPreset = (value: number) => {
    setUnit(sizePresets.unit);
    setSizeInput(String(value));
  };
  const placePresetOrder = (presetIndex: number, nonce: number) => {
    if (isPrediction) return void toast.error("Hotkey orders trade perps only");
    const value = sizePresets.values[presetIndex];
    if (value === undefined) return void toast.error(`Size preset ${presetIndex + 1} isn't set`);
    setOrderType("market");
    applyPreset(value);
    setHotkeySubmit(nonce);
  };

  useTicketIntent({ id, config, link, market, setIsLong, setOrderType, setLimit, placePresetOrder });

  const isLimit = !isPrediction && orderType === "limit";
  const limitPrice = limit.marketId === market.id ? Number(limit.value) || 0 : 0;
  const last = ticker?.last ?? 0;

  let quote: Quote;
  if (isPrediction) {
    const side: Side = isLong ? "yes" : "no";
    const price = isLong ? last : 1 - last;
    const amount = Number(amountInput) || 0;
    const shares = price > 0 ? amount / price : 0;
    const fee = amount * PREDICT_FEE;
    quote = {
      side,
      price,
      size: shares,
      cost: amount + fee,
      fee,
      label: `Buy ${isLong ? "Yes" : "No"}${amount > 0 ? ` ${formatUsd(amount)}` : ""}`,
      rows: [
        ["Est. shares", formatNumber(shares, 2)],
        ["Avg price", formatCents(price)],
        ["To win", formatUsd(shares)],
        [`Fee (${formatNumber(PREDICT_FEE * 100, 1)}%)`, formatUsd(fee)],
      ],
    };
  } else {
    const side: Side = isLong ? "long" : "short";
    const top = isLong ? book?.asks[0]?.price : book?.bids[0]?.price;
    const price = isLimit ? limitPrice : (top ?? last);
    const sizeNum = Number(sizeInput) || 0;
    const size = unit === "base" ? sizeNum : price > 0 ? sizeNum / price : 0;
    const notional = size * price;
    const fee = notional * TAKER_FEE;
    const margin = reduceOnly ? 0 : marginFor(notional, leverage);
    quote = {
      side,
      price,
      size,
      cost: margin + fee,
      fee,
      label: `${isLong ? "Long" : "Short"}${size > 0 ? ` ${trim(size)}` : ""} ${market.symbol}`,
      rows: [
        ["Est. entry", price > 0 ? formatNumber(price, market.decimals) : "—"],
        ["Est. liq.", price > 0 && !reduceOnly ? formatNumber(estLiq(price, side, leverage), market.decimals) : "—"],
        ["Fee", formatUsd(fee)],
        ["Margin req.", formatUsd(margin)],
      ],
    };
  }

  const perpSide: PerpSide = isLong ? "long" : "short";
  const priceDecimals = stepDecimals(market.tick, market.decimals);
  // legs apply only while the section is visible and open (what you see is what gets sent)
  const hasTpsl = !isPrediction && !reduceOnly && tpsl.open;
  const legs: TpslLegs = hasTpsl ? resolveLegs(tpsl, quote.price, perpSide) : {};
  const tpslErrors = validateTpsl({ entry: quote.price, side: perpSide, ...legs });
  const tpslError = tpslErrors.takeProfit ?? tpslErrors.stopLoss;
  const tpslRows = tpslReviewRows(legs, market.decimals);

  const reducible = isPrediction ? -1 : findReducible(positions, market, quote.side);
  const reason = blockReason();

  function blockReason(): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (market.isolatedOnly) return "Isolated-margin market, not supported yet";
    if (feed.status !== "live") return `${VENUE_LABEL[market.venue]} not connected`;
    // ticket only buys predictions; perps may still reduce
    if (gate === "geo_blocked" && (isPrediction || !reduceOnly)) return isPrediction ? "Buying not available in your region" : "Not available in your region";
    if (busyUntil > now) return `Busy, retrying in ${Math.ceil((busyUntil - now) / 1000)}s`;
    if (isLimit && limitPrice <= 0) return "Enter a limit price";
    if (quote.size <= 0) return isPrediction ? "Enter an amount" : "Enter a size";
    if (isPrediction && Number(amountInput) < PREDICT_MIN_USD) return `Minimum ${formatUsd(PREDICT_MIN_USD, 0)}`;
    if (reduceOnly && reducible < 0) return "No position to reduce";
    if (reduceOnly && quote.size > positions[reducible].size) return "Size exceeds position";
    if (tpslError) return tpslError;
    if (insufficient(quote.cost, availableUsd)) return isPrediction ? "Insufficient balance" : "Insufficient margin";
    return null;
  }

  const describe = `${quote.label}${isPrediction ? "" : ` ${market.name}`} on ${VENUE_LABEL[market.venue]}`;

  const settle = () => {
    setFlight(null);
    busy.current = false;
  };

  async function execute() {
    if (busy.current || reason) return;
    busy.current = true;
    setReview(null);
    const approved = await authorize(isPrediction ? `${describe} · ${market.name}` : describe);
    if (!approved) {
      busy.current = false;
      toast.info("Touch ID cancelled");
      return;
    }
    // one clientId per click: the venue (and orderStatus) dedupe on it
    const order = buildOrder(crypto.randomUUID());
    const sent: Flight = { clientId: order.clientId, venue: market.venue, phase: "sending", since: Date.now(), describe, label: quote.label, requested: quote.size };
    setFlight(sent);
    try {
      report(await source.placeOrder(market.venue, order), sent);
      settle();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") return setFlight({ ...sent, phase: "checking", since: Date.now() });
      settle();
      onError(err);
    }
  }

  /** Manual only: ask the venue what became of the unconfirmed order. */
  async function refresh() {
    if (!flight || refreshing) return;
    setRefreshing(true);
    try {
      const result = await source.orderStatus(flight.venue, flight.clientId);
      if (result === null) toast.error(`Order didn't go through: ${flight.describe}. Nothing was filled.`);
      else report(result, flight);
      settle();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind !== "unknown") toast.error(`Couldn't check the order: ${err.message}`);
      setFlight({ ...flight, since: Date.now() });
    } finally {
      setRefreshing(false);
    }
  }

  function report(result: OrderResult, f: Flight) {
    // venue answered: whatever gated it this session no longer holds
    if (useUi.getState().venueGates[f.venue]) useUi.getState().setVenueGate(f.venue, null);
    const price = result.avgPrice ?? quote.price;
    const at = isPrediction ? formatCents(price) : `$${formatNumber(price, market.decimals)}`;
    const o =
      result.status === "filled"
        ? { level: "success" as const, text: `Filled ${f.label} @ ${at} · ${VENUE_LABEL[f.venue]}` }
        : orderOutcome(result, f.describe, f.requested, at);
    toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
    if (o.level !== "error") setTpsl(clearTpslLegs);
    if (result.status === "filled" || result.status === "partially_filled") playFill();
  }

  function onError(err: ErrorDto) {
    const venue = VENUE_LABEL[market.venue];
    switch (err.kind) {
      case "rejected":
        if (err.code === BETA_CODE) {
          useUi.getState().setVenueGate(market.venue, "beta_required");
          return toast.info(`${venue} needs a beta access code for this wallet`);
        }
        return toast.error(`Rejected by ${venue}: ${err.message}`, { duration: Infinity });
      case "geo_blocked":
        useUi.getState().setVenueGate(market.venue, "geo_blocked");
        return toast.error(`${venue}: not available in your region`);
      case "not_onboarded":
        useUi.getState().setVenueGate(market.venue, "not_onboarded");
        return toast.info(err.message);
      case "rate_limited":
        setBusyUntil(Date.now() + (err.retryAfterMs ?? 5_000));
        return toast.warning(`${venue} is busy. Try again in a moment.`);
      case "signer":
        return toast.info("Touch ID cancelled");
      case "auth":
        return toast.error("Connect a wallet to trade");
      default:
        return toast.error(`Order failed: ${err.message}`, { duration: Infinity });
    }
  }

  /** Wire order (crates/model OrderRequest): decimal strings. */
  function buildOrder(clientId: string): OrderRequest {
    const kind: OrderRequest["kind"] = isLimit
      ? { type: "limit", price: decimal(limitPrice, market.decimals), tif: "gtc" }
      : { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS };
    if (isPrediction) {
      return {
        clientId,
        symbol: market.symbol,
        side: "buy",
        outcome: quote.side,
        kind,
        size: { unit: "usd", value: decimal(Number(amountInput) || 0, 2) },
        reduceOnly: false,
      };
    }
    return {
      clientId,
      symbol: market.symbol,
      side: quote.side === "long" ? "buy" : "sell",
      kind,
      size: { unit: "base", value: decimal(quote.size, stepDecimals(market.lot, 6)) },
      reduceOnly,
      leverage,
      takeProfit: wireTpsl(legs.takeProfit, priceDecimals),
      stopLoss: wireTpsl(legs.stopLoss, priceDecimals),
    };
  }

  function submit() {
    if (busy.current || flight || reason) return;
    if (!review) {
      const r = needsReview(
        isPrediction
          ? { kind: "prediction", amountUsd: Number(amountInput) || 0 }
          : { kind: "perp", notional: quote.size * quote.price, leverage, reduceOnly },
        availableUsd,
        { confirmOrders, largeOrderPct },
      );
      if (r.review) return setReview({ pct: r.pct });
    }
    void execute();
  }

  // the hotkey has no button to grey out: say why it didn't go
  const submitFromHotkey = useEffectEvent(() => {
    const blocked = busy.current || flight ? "An order is still in flight" : reason;
    if (blocked) return void toast.error(blocked);
    submit();
  });
  useEffect(() => {
    if (hotkeySubmit) submitFromHotkey();
  }, [hotkeySubmit]);

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.metaKey && e.key === "Enter") {
      e.preventDefault();
      return submit();
    }
    if (e.metaKey || e.ctrlKey || e.altKey || isTyping(e.target)) return;
    // Select listbox and review dialog portal through React; their keys must not flip the side
    if ((e.target as HTMLElement).closest?.("[role=listbox],[role=dialog]")) return;
    const key = e.key.toLowerCase();
    if (key === "b") setIsLong(true);
    if (key === "s") setIsLong(false);
  }

  const sizePct = available > 0 ? Math.min(100, (quote.cost / available) * 100) : 0;
  const setSizePct = (pct: number) => {
    if (quote.price <= 0) return;
    const notional = (available * pct) / 100 / (1 / leverage + TAKER_FEE);
    setSizeInput(unit === "base" ? trim(notional / quote.price) : trim(notional, 2));
  };
  const lot = market.lot ?? DEFAULT_LOT;
  const presetChips = sizePresets.values.map((value) => ({
    label: sizePresets.unit === "usd" ? `$${formatNumber(value, stepDecimals(value, 0))}` : `${value} ${market.symbol}`,
    onClick: () => applyPreset(value),
  }));
  const applyRiskSize = (size: number, stop: number) => {
    setUnit("base");
    setSizeInput(String(size));
    setTpsl((t) => ({ ...t, sl: { ...t.sl, mode: "price", trigger: decimal(stop, priceDecimals) } }));
  };
  const toggleUnit = () => {
    const n = Number(sizeInput) || 0;
    if (n > 0 && quote.price > 0) setSizeInput(unit === "base" ? trim(n * quote.price, 2) : trim(n / quote.price));
    setUnit(unit === "base" ? "usd" : "base");
  };

  const sidePrice = (long: boolean) => {
    if (isPrediction) return last > 0 ? formatCents(long ? last : 1 - last) : "—";
    const p = (long ? book?.asks[0]?.price : book?.bids[0]?.price) ?? last;
    return p > 0 ? formatNumber(p, market.decimals) : "—";
  };
  const addAmount = (usd: number) => setAmountInput(trim((Number(amountInput) || 0) + usd, 2));
  const maxAmount = () => setAmountInput(trim(Math.max(0, available / (1 + PREDICT_FEE)), 2));
  const canTrade = wallet.kind === "key";

  return (
    <div
      tabIndex={-1}
      onKeyDown={onKeyDown}
      aria-label={`Order ticket ${market.name}`}
      className="flex h-full flex-col gap-4 overflow-auto p-4 text-[12px] outline-none"
    >
      <SideToggle
        id={id}
        label={isPrediction ? "Outcome" : "Side"}
        isLong={isLong}
        onChange={setIsLong}
        sides={[
          { long: true, word: isPrediction ? "Yes" : "Long", price: sidePrice(true), hint: "B" },
          { long: false, word: isPrediction ? "No" : "Short", price: sidePrice(false), hint: "S" },
        ]}
      />

      {!isPrediction && (
        <Segmented
          label="Order type"
          value={orderType}
          onChange={(v) => setOrderType(v as "market" | "limit")}
          items={[
            { value: "market", label: "Market" },
            { value: "limit", label: "Limit" },
          ]}
        />
      )}

      {isLimit && (
        <AmountField
          id={`${id}-price`}
          label="Limit price"
          value={limit.marketId === market.id ? limit.value : ""}
          placeholder={last ? formatNumber(last, market.decimals) : "0"}
          onChange={(v) => setLimit({ marketId: market.id, value: v })}
          step={market.tick}
          suffix={<span className="text-muted-foreground">USD</span>}
        />
      )}

      {isPrediction ? (
        <AmountField
          id={`${id}-amount`}
          label="Amount"
          aside={canTrade && availableUsd !== undefined ? `Available ${formatUsd(available)}` : undefined}
          value={amountInput}
          placeholder="0.00"
          onChange={setAmountInput}
          step={USD_STEP}
          suffix={<span className="text-muted-foreground">USD</span>}
          chips={[
            ...[10, 50, 100].map((usd) => ({ label: `+$${usd}`, onClick: () => addAmount(usd) })),
            { label: "Max", onClick: maxAmount },
          ]}
        />
      ) : (
        <>
          <AmountField
            id={`${id}-size`}
            label="Size"
            aside={canTrade && availableUsd !== undefined ? `Available ${formatUsd(available)}` : undefined}
            value={sizeInput}
            placeholder="0"
            onChange={setSizeInput}
            step={unit === "base" ? lot : USD_STEP}
            suffix={
              <button
                type="button"
                tabIndex={-1}
                onClick={toggleUnit}
                aria-label={`Size in ${unit === "base" ? market.symbol : "USD"}, switch to ${unit === "base" ? "USD" : market.symbol}`}
                className="flex items-center gap-1 rounded-md px-1.5 py-1 text-muted-foreground hover:bg-panel-2 hover:text-foreground"
              >
                {unit === "base" ? market.symbol : "USD"}
                <IconArrowsExchange className="h-3.5 w-3.5" aria-hidden />
              </button>
            }
            chips={[...SIZE_PCT_CHIPS.map((pct) => ({ label: pct === 100 ? "Max" : `${pct}%`, onClick: () => setSizePct(pct) })), ...presetChips]}
          />
          {/* mouse aid: kept out of Tab order */}
          <Slider
            aria-label="Size as % of available margin"
            value={[sizePct]}
            onValueChange={([pct]) => setSizePct(pct)}
            max={100}
            step={1}
            thumbTabIndex={-1}
          />
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <Label htmlFor={`${id}-lev`} className="text-[12px] font-normal text-muted-foreground">
                Leverage
              </Label>
              <Select value={String(leverage)} onValueChange={(v) => setLeverage(Number(v))}>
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
            <CheckField id={`${id}-reduce`} label="Reduce only" checked={reduceOnly} onChange={setReduceOnly} />
          </div>
          {!reduceOnly && (
            <TpslSection id={id} draft={tpsl} onChange={setTpsl} entry={quote.price} side={perpSide} decimals={market.decimals} errors={tpslErrors}>
              <RiskSizing id={`${id}-risk`} entry={quote.price} available={available} lot={lot} symbol={market.symbol} onApply={applyRiskSize} />
            </TpslSection>
          )}
        </>
      )}

      <dl className="flex flex-col gap-2 rounded-control bg-background/40 p-3">
        {quote.rows.map(([k, v]) => {
          const highlight = k === "To win";
          return (
            <div key={k} className="flex items-baseline justify-between">
              <dt className="text-muted-foreground">{k}</dt>
              <dd className={cn("font-mono tabular-nums", highlight && "text-[14px] font-semibold text-pos")}>{v}</dd>
            </div>
          );
        })}
        {isPrediction && <p className="pt-1 text-[11px] text-faint">Fills at current ask · custodial via Jupiter</p>}
      </dl>

      <div className="mt-auto flex flex-col gap-2">
        {flight?.phase === "checking" && (
          <CheckingStatus stale={now - flight.since > STILL_CHECKING_MS} refreshing={refreshing} onRefresh={refresh} />
        )}
        {(gate === "not_onboarded" || gate === "beta_required") && wallet.kind === "key" ? (
          <VenueSetupCta venue={market.venue} beta={gate === "beta_required"} />
        ) : wallet.kind === "none" ? (
          <Button
            variant="secondary"
            className="h-11 w-full rounded-control text-[13px] font-semibold"
            onClick={() => useUi.getState().set({ settingsOpen: true })}
          >
            Connect wallet
          </Button>
        ) : (
          <SubmitButton reason={reason} flight={flight} isLong={isLong} label={quote.label} onSubmit={submit} />
        )}
      </div>

      <Dialog open={review !== null} onOpenChange={(isOpen) => (isOpen ? null : setReview(null))}>
        <DialogContent
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            confirmRef.current?.focus();
          }}
        >
          <DialogHeader>
            <DialogTitle>Review order</DialogTitle>
            <DialogDescription>{isPrediction ? `${describe} · ${market.name}` : describe}</DialogDescription>
          </DialogHeader>
          {review?.pct !== undefined ? (
            <p className="text-[12px]">
              This order uses <span className="font-mono text-warn tabular-nums">{Math.round(review.pct)}%</span> of your available balance.
            </p>
          ) : null}
          <dl className="flex flex-col gap-1.5 text-[12px]">
            <div className="flex justify-between">
              <dt className="text-muted-foreground">Type</dt>
              <dd>{isLimit ? "Limit" : "Market"}</dd>
            </div>
            {!isPrediction && (
              <div className="flex justify-between">
                <dt className="text-muted-foreground">Leverage</dt>
                <dd className="font-mono">{leverage}x</dd>
              </div>
            )}
            {[...quote.rows, ...tpslRows].map(([k, v]) => (
              <div key={k} className="flex justify-between">
                <dt className="text-muted-foreground">{k}</dt>
                <dd className="font-mono tabular-nums">{v}</dd>
              </div>
            ))}
          </dl>
          <DialogFooter>
            <Button variant="secondary" onClick={() => setReview(null)}>
              Cancel
            </Button>
            <Button ref={confirmRef} onClick={() => void execute()} disabled={reason !== null}>
              Confirm {quote.label}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}

/** Disabled: a focusable wrapper carries the reason tooltip (disabled buttons get no focus or hover). */
function SubmitButton({
  reason,
  flight,
  isLong,
  label,
  onSubmit,
}: {
  reason: string | null;
  flight: Flight | null;
  isLong: boolean;
  label: string;
  onSubmit: () => void;
}) {
  const isDisabled = reason !== null || flight !== null;
  const idleText = reason ?? label;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span tabIndex={reason ? 0 : undefined} className="block rounded-control outline-none focus-visible:ring-2 focus-visible:ring-ring">
          <Button
            onClick={onSubmit}
            disabled={isDisabled}
            className={cn(
              "h-11 w-full rounded-control text-[13px] font-semibold disabled:opacity-100",
              isDisabled ? "bg-panel-2 text-muted-foreground" : isLong ? SUBMIT_LONG : SUBMIT_SHORT,
            )}
          >
            {flight ? <IconLoader2 className="animate-spin" aria-hidden /> : null}
            {flight ? (flight.phase === "sending" ? "Submitting…" : "Waiting for the venue") : idleText}
            {isDisabled ? null : <kbd className="ml-1 font-mono text-[11px] opacity-60">⌘↵</kbd>}
          </Button>
        </span>
      </TooltipTrigger>
      {reason ? <TooltipContent>{reason}</TooltipContent> : null}
    </Tooltip>
  );
}

function CheckingStatus({ stale, refreshing, onRefresh }: { stale: boolean; refreshing: boolean; onRefresh: () => void }) {
  return (
    <div role="status" className="flex items-center justify-between gap-2 rounded-control bg-warn/10 px-3 py-2 text-warn">
      <span className="flex min-w-0 items-center gap-2">
        <IconLoader2 className="h-3.5 w-3.5 shrink-0 animate-spin" aria-hidden />
        <span className="min-w-0">{stale ? "Still checking. Don't place it again." : "Checking order status…"}</span>
      </span>
      {stale && (
        <Button size="xs" variant="secondary" disabled={refreshing} onClick={onRefresh}>
          {refreshing ? "Checking…" : "Refresh"}
        </Button>
      )}
    </div>
  );
}

/** Venue said not_onboarded: the one-time setup replaces the submit button. */
function VenueSetupCta({ venue, beta }: { venue: Market["venue"]; beta: boolean }) {
  const [running, setRunning] = useState(false);
  const agent = useAccount((s) => s.wallet.pacificaAgent);
  const go = async (action: () => unknown) => {
    setRunning(true);
    await action();
    setRunning(false);
  };
  if (venue === "phoenix") {
    return (
      <div className="flex flex-col gap-1.5">
        <Button className="skeuo h-11 w-full rounded-control text-[13px] font-semibold" disabled={running} onClick={() => go(activatePhoenix)}>
          {running && <IconLoader2 className="animate-spin" aria-hidden />}
          Activate Phoenix
        </Button>
        <p className="text-center text-[11px] text-muted-foreground">{PHOENIX_RENT_NOTE}</p>
      </div>
    );
  }
  if (beta) {
    return (
      <div className="flex flex-col items-center gap-1.5">
        <PacificaBetaCode />
        <p className="text-center text-[11px] text-muted-foreground">{VENUE_LABEL[venue]} is invite-only. Enter your beta code.</p>
      </div>
    );
  }
  if (venue === "pacifica" && !agent) {
    return (
      <div className="flex flex-col gap-1.5">
        <Button className="skeuo h-11 w-full rounded-control text-[13px] font-semibold" disabled={running} onClick={() => go(approvePacificaKey)}>
          {running && <IconLoader2 className="animate-spin" aria-hidden />}
          Approve trading key
        </Button>
        <p className="text-center text-[11px] text-muted-foreground">One-time. Lets Desk sign Pacifica orders without your main key.</p>
      </div>
    );
  }
  if (venue === "pacifica") {
    return (
      <div className="flex flex-col gap-1.5">
        <Button className="skeuo h-11 w-full rounded-control text-[13px] font-semibold" disabled title={PACIFICA_DEPOSIT_BLOCKED}>
          Deposit to Pacifica
        </Button>
        <p className="text-center text-[11px] text-muted-foreground">Pacifica needs USDC collateral first. {PACIFICA_DEPOSIT_BLOCKED}.</p>
      </div>
    );
  }
  return <p className="text-center text-[12px] text-muted-foreground">{VENUE_LABEL[venue]} account isn't set up yet.</p>;
}

/**
 * Applies orderbook / event-card prefill sent on this ticket's link group ("none" = unlinked tickets),
 * or a hotkey order addressed to this ticket.
 */
function useTicketIntent(p: {
  id: string;
  config: Config;
  link: LinkColor;
  market: Market;
  setIsLong: (v: boolean) => void;
  setOrderType: (v: "market" | "limit") => void;
  setLimit: (v: { marketId: string; value: string }) => void;
  placePresetOrder: (presetIndex: number, nonce: number) => void;
}) {
  const intent = useUi((s) => s.ticketIntent);
  const seen = useRef(intent?.nonce);
  const { id, config, link, market, setIsLong, setOrderType, setLimit, placePresetOrder } = p;

  useEffect(() => {
    if (!intent || intent.nonce === seen.current) return;
    seen.current = intent.nonce;
    // unlinked sender reaches only unlinked tickets; colour groups stay untouched
    if (intent.ticketId ? intent.ticketId !== id : intent.link !== link) return;
    if (intent.market) {
      if (link === "none") useBoards.getState().updateWidget(id, { config: { ...config, market: intent.market } });
      else useBoards.getState().setLinkMarket(link, intent.market);
    }
    if (intent.side) setIsLong(intent.side === "long" || intent.side === "yes");
    if (intent.presetOrder !== undefined) return placePresetOrder(intent.presetOrder, intent.nonce);
    if (intent.price === undefined) return;
    const target = intent.market ? findMarket(intent.market) : market;
    if (!target || target.kind === "prediction") return;
    setOrderType("limit");
    setLimit({ marketId: target.id, value: String(intent.price) });
  }, [intent, id, config, link, market, setIsLong, setOrderType, setLimit, placePresetOrder]);
}

/** Big Long/Short (Yes/No) buttons with live price; active side slides and lifts (skeuo). */
function SideToggle({
  id,
  label,
  isLong,
  onChange,
  sides,
}: {
  id: string;
  label: string;
  isLong: boolean;
  onChange: (long: boolean) => void;
  sides: { long: boolean; word: string; price: string; hint: string }[];
}) {
  return (
    <div role="radiogroup" aria-label={label} className="grid grid-cols-2 gap-1 rounded-control bg-background/40 p-1">
      {sides.map((s) => {
        const active = s.long === isLong;
        const tone = s.long ? "text-pos" : "text-neg";
        return (
          <button
            key={s.word}
            type="button"
            role="radio"
            aria-checked={active}
            title={`${s.word} (${s.hint})`}
            onClick={() => onChange(s.long)}
            className={cn(
              "relative flex h-12 flex-col items-center justify-center rounded-[8px] transition-colors duration-150",
              active ? tone : "text-muted-foreground hover:text-foreground",
            )}
          >
            {active && (
              <motion.span
                layoutId={`${id}-side`}
                className={cn("skeuo absolute inset-0 rounded-[8px]", s.long ? "bg-pos/15" : "bg-neg/15")}
                transition={{ type: "spring", stiffness: 500, damping: 40 }}
              />
            )}
            <span className="relative text-[13px] font-semibold">{s.word}</span>
            <span className="relative font-mono text-[11px] opacity-80">{s.price}</span>
          </button>
        );
      })}
    </div>
  );
}

function Segmented({
  label,
  value,
  onChange,
  items,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  items: { value: string; label: string }[];
}) {
  return (
    <ToggleGroup
      type="single"
      aria-label={label}
      value={value}
      onValueChange={(v) => v && onChange(v)}
      spacing={0}
      className="w-full rounded-control bg-background/40 p-0.5"
    >
      {items.map((item) => (
        <ToggleGroupItem
          key={item.value}
          value={item.value}
          size="sm"
          className="flex-1 rounded-[8px]! text-[12px] text-muted-foreground data-[state=on]:bg-panel-2 data-[state=on]:text-foreground"
        >
          {item.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}

/** Label row + large numeric input with suffix + optional quick-fill chips. */
function AmountField({
  id,
  label,
  aside,
  value,
  placeholder,
  onChange,
  step,
  suffix,
  chips,
}: {
  id: string;
  label: string;
  aside?: string;
  value: string;
  placeholder: string;
  onChange: (v: string) => void;
  /** ↑/↓ increment (tick or lot) */
  step: number;
  suffix: ReactNode;
  chips?: { label: string; onClick: () => void }[];
}) {
  function onArrow(e: KeyboardEvent<HTMLInputElement>) {
    const direction = ARROW_DIRECTION[e.key];
    if (!direction) return;
    e.preventDefault();
    const delta = direction * step * (e.shiftKey ? SHIFT_STEP_MULTIPLIER : 1);
    const snapped = Math.round((Number(value) || 0) / step) * step;
    onChange(Math.max(0, snapped + delta).toFixed(stepDecimals(step, 0)));
  }

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between">
        <Label htmlFor={id} className="text-[12px] font-normal text-muted-foreground">
          {label}
        </Label>
        {aside && <span className="font-mono text-[11px] text-muted-foreground">{aside}</span>}
      </div>
      <div className="flex h-12 items-center gap-2 rounded-control bg-background/40 px-3 ring-ring/50 focus-within:ring-2">
        <input
          id={id}
          inputMode="decimal"
          autoComplete="off"
          placeholder={placeholder}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={onArrow}
          className="min-w-0 flex-1 bg-transparent font-mono text-[18px] outline-none placeholder:text-faint"
        />
        {suffix}
      </div>
      {chips ? (
        <div className="grid grid-cols-4 gap-1">
          {chips.map((c) => (
            <button
              key={c.label}
              type="button"
              tabIndex={-1}
              onClick={c.onClick}
              className="h-7 truncate rounded-md bg-background/40 px-1 font-mono text-[11px] text-muted-foreground transition-colors hover:bg-panel-2 hover:text-foreground"
            >
              {c.label}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function CheckField({ id, label, checked, onChange }: { id: string; label: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <div className="flex items-center gap-2">
      <Checkbox id={id} checked={checked} onCheckedChange={(v) => onChange(v === true)} />
      <Label htmlFor={id} className="text-[12px] font-normal">
        {label}
      </Label>
    </div>
  );
}

const orderTicket: WidgetModule<Config> = {
  type: "order-ticket",
  title: "Order ticket",
  group: "Trading",
  usesMarket: true,
  supports: () => true,
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" } },
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 10 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Pick the market from the header. B / S switch side, ⌘↵ submits.</p>,
  View: ({ id, config, market }) => {
    const resolved = market.venue === "merged" ? undefined : findMarket(market);
    if (!resolved) return <WidgetEmpty message="Pick a single-venue market to trade." />;
    return <Ticket id={id} config={config} market={resolved} />;
  },
};

export default orderTicket;
