import { useEffect, useEffectEvent, useRef, useState, type KeyboardEvent } from "react";
import { toast } from "sonner";
import { motion } from "motion/react";
import { IconArrowsExchange, IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Slider } from "@/components/ui/slider";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { playFill } from "@/lib/sound";
import { WidgetEmpty } from "@/board/WidgetStates";
import { formatCents, formatNumber, formatUsd } from "@/lib/format";
import { isTyping } from "@/lib/hotkeys";
import { authorize } from "@/lib/touchId";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { BETA_CODE, PHOENIX_RENT_NOTE, activatePhoenix, approvePacificaKey } from "@/lib/venueSetup";
import { PacificaBetaCode } from "@/components/PacificaBetaCode";
import { VENUE_LABEL, isPerpVenue, type ErrorDto, type Market, type MarketRef, type OrderRequest, type OrderResult, type Side } from "@/model";
import {
  DEFAULT_SLIPPAGE_BPS,
  PREDICT_MIN_USD,
  TAKER_FEE,
  decimal,
  estLiq,
  findReducible,
  floorToStep,
  insufficient,
  leverageError,
  marginFor,
  needsReview,
  orderOutcome,
  priceError,
  sizeError,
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
import { noteSubmit, record } from "@/store/journal";
import { useSettings } from "@/store/settings";
import { openFunds, useUi } from "@/store/ui";
import type { WidgetModule } from "@/widgets/types";
import { AdvancedFields, LadderPreview } from "./AdvancedFields";
import { AmountField, CheckField } from "./fields";
import {
  DEFAULT_DRAFT,
  TYPE_INFO,
  algoKind,
  draftError,
  isSplit,
  isStop,
  ladderAverage,
  ladderFor,
  reviewLeverage,
  rungError,
  previewRows,
  summarizeBatch,
  supportsPostOnly,
  supportsTpsl,
  typeLabel,
  type AdvancedDraft,
  type TicketType,
} from "./orderTypes";
import type { DesignerInputs } from "./designerDraft";
import { RiskSizing } from "./RiskSizing";
import { LeverageField } from "./LeverageField";
import { EMPTY_TPSL, TpslSection, clearTpslLegs, resolveLegs, tpslReviewRows, type TpslLegs } from "./TpslSection";
import { TypeMenu } from "./TypeMenu";
import { useDesignerDraft } from "./useDesignerDraft";
import { PredictionQuotePreview, predictionQuoteRows, usePredictionQuote } from "./predictionQuote";
import { PreTradeCheck } from "./preTrade";
import { SpotTicket } from "./spot";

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
const DEFAULT_LOT = 0.01;
const SUBMIT_LONG = "skeuo bg-pos text-neutral-950 hover:bg-pos/90";
const SUBMIT_SHORT = "skeuo bg-neg text-neutral-950 hover:bg-neg/90";
const USD_STEP = 1;
const USD_DECIMALS = 2;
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
  /** Thumb position while dragging: the size is floored to the lot, so the derived % lags and jumps. */
  const [dragPct, setDragPct] = useState<number | null>(null);
  const [orderType, setOrderType] = useState<TicketType>("market");
  const [draft, setDraft] = useState<AdvancedDraft>(DEFAULT_DRAFT);
  const patchDraft = (patch: Partial<AdvancedDraft>) => setDraft((d) => ({ ...d, ...patch }));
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

  /** Chart right-click: Click mode places right away, anything else prefills a limit. */
  const applyChartPrice = (target: Market, price: number, nonce: number) => {
    setLimit({ marketId: target.id, value: String(price) });
    if (orderType !== "click") return setOrderType("limit");
    if (draft.clickSide !== "auto") setIsLong(draft.clickSide === "buy");
    setHotkeySubmit(nonce);
  };

  useTicketIntent({ id, config, link, market, setIsLong, applyChartPrice, placePresetOrder });

  const type: TicketType = isPrediction ? "market" : orderType;
  const route = TYPE_INFO[type].route;
  const limitPrice = limit.marketId === market.id ? Number(limit.value) || 0 : 0;
  const last = ticker?.last ?? 0;
  const venueQuote = usePredictionQuote(market.symbol, isLong ? "yes" : "no", Number(amountInput) || 0, isPrediction);
  const lot = market.lot ?? DEFAULT_LOT;
  // unknown lot: any precision (the venue decides)
  const lotDecimals = market.lot ? stepDecimals(market.lot, 0) : undefined;
  const minOrder = Math.max(lot, market.minSize ?? 0);
  // taker side fills market orders; own side (touch) is where makers rest
  const takerTop = isLong ? book?.asks[0]?.price : book?.bids[0]?.price;
  const touch = (isLong ? book?.bids[0]?.price : book?.asks[0]?.price) ?? last;
  let rungs: ReturnType<typeof ladderFor> = [];

  /** Price used to size and estimate the order before any fill. */
  function referencePrice(): number {
    switch (type) {
      case "limit":
      case "click":
        return limitPrice;
      case "stop_limit":
        return Number(draft.stopLimit) || 0;
      case "stop_market":
        return Number(draft.trigger) || 0;
      case "scale": {
        const a = Number(draft.priceA) || 0;
        const b = Number(draft.priceB) || 0;
        return a > 0 && b > 0 ? (a + b) / 2 : 0;
      }
      case "scale_side":
        return touch;
      default:
        return takerTop ?? last;
    }
  }

  let quote: Quote;
  if (isPrediction) {
    const side: Side = isLong ? "yes" : "no";
    const price = isLong ? last : 1 - last;
    const amount = Number(amountInput) || 0;
    const shares = venueQuote?.contracts ?? (price > 0 ? amount / price : 0);
    // fees come out of the deposit: the amount is all that leaves the account
    quote = {
      side,
      price: venueQuote?.avgPrice ?? price,
      size: shares,
      cost: amount,
      fee: venueQuote?.feeUsd ?? 0,
      label: `Buy ${isLong ? "Yes" : "No"}${amount > 0 ? ` ${formatUsd(amount)}` : ""}`,
      rows: venueQuote ? predictionQuoteRows(venueQuote) : [],
    };
  } else {
    const side: Side = isLong ? "long" : "short";
    const orderSide = isLong ? "buy" : "sell";
    const reference = referencePrice();
    const sizeNum = Number(sizeInput) || 0;
    const size = unit === "base" ? sizeNum : reference > 0 ? sizeNum / reference : 0;
    rungs = ladderFor(type, draft, { side: orderSide, size, quote: touch, tick: market.tick, lot, minOrder, venue: market.venue });
    const price = ladderAverage(rungs) || reference;
    const notional = size * price;
    const fee = notional * TAKER_FEE;
    const margin = reduceOnly ? 0 : marginFor(notional, leverage);
    const verb = route === "single" ? "" : `${TYPE_INFO[type].name} `;
    quote = {
      side,
      price,
      size,
      cost: margin + fee,
      fee,
      label: `${verb}${isLong ? "Long" : "Short"}${size > 0 ? ` ${trim(size)}` : ""} ${market.symbol}`,
      rows: [
        [rungs.length ? "Avg price" : "Est. entry", price > 0 ? formatNumber(price, market.decimals) : "—"],
        ...previewRows(type, draft, { size, lot, quote: touch, side: orderSide, symbol: market.symbol, decimals: market.decimals }),
        ["Est. liq.", price > 0 && !reduceOnly ? formatNumber(estLiq(price, side, leverage), market.decimals) : "—"],
        ["Fee", formatUsd(fee)],
        ["Margin req.", formatUsd(margin)],
      ],
    };
  }

  const perpSide: PerpSide = isLong ? "long" : "short";
  const priceDecimals = stepDecimals(market.tick, market.decimals);
  // legs apply only while the section is visible and open (what you see is what gets sent)
  const hasTpsl = !isPrediction && !reduceOnly && tpsl.open && supportsTpsl(type);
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
    if (type === "click" && limitPrice <= 0) return "Right-click the chart to place";
    if (type === "limit" && limitPrice <= 0) return "Enter a limit price";
    if (isStop(type) && market.venue === "phoenix") return "Phoenix has no stop orders";
    if (quote.size <= 0) return isPrediction ? "Enter an amount" : "Enter a size";
    const typeError = isPrediction ? null : draftError(type, draft, { venue: market.venue, size: quote.size, minOrder, side: isLong ? "buy" : "sell", last });
    if (typeError) return typeError;
    const inputError = isPrediction ? null : perpInputError();
    if (inputError) return inputError;
    const rungsError = rungError(rungs, minOrder);
    if (rungsError) return rungsError;
    if (type === "scale" && rungs.length === 0) return "Ladder isn't ready";
    if (isPrediction && Number(amountInput) < PREDICT_MIN_USD) return `Minimum ${formatUsd(PREDICT_MIN_USD, 0)}`;
    if (reduceOnly && reducible < 0) return "No position to reduce";
    if (reduceOnly && quote.size > positions[reducible].size) return "Size exceeds position";
    if (tpslError) return tpslError;
    if (insufficient(quote.cost, availableUsd)) return isPrediction ? "Insufficient balance" : "Insufficient margin";
    return null;
  }

  /** Size on lot (a USD size is converted, so only the minimum applies), typed prices on tick, leverage in range. */
  function perpInputError(): string | null {
    const sizeProblem = sizeError(quote.size, { minOrder, lot: unit === "base" ? market.lot : undefined, symbol: market.symbol });
    if (sizeProblem) return sizeProblem;
    const priceProblem = typedPrices().map(([name, price]) => priceError(price, market.tick, name)).find((e) => e !== null);
    if (priceProblem) return priceProblem;
    return route === "algo" ? null : leverageError(leverage, market.maxLeverage);
  }

  function typedPrices(): [string, number][] {
    switch (type) {
      case "limit":
        return [["Limit price", limitPrice]];
      case "stop_limit":
        return [["Trigger price", Number(draft.trigger)], ["Limit price", Number(draft.stopLimit)]];
      case "stop_market":
        return [["Trigger price", Number(draft.trigger)]];
      default:
        return [];
    }
  }

  const applyDesigned = (next: DesignerInputs) => {
    setIsLong(next.isLong);
    setLimit({ marketId: market.id, value: next.limit });
    setDraft(next.draft);
    setTpsl(next.tpsl);
  };
  const designer = useDesignerDraft({
    id,
    marketId: market.id,
    isEnabled: !isPrediction,
    inputs: { type, isLong, limit: limit.marketId === market.id ? limit.value : "", draft, tpsl },
    source: { type, isLong, limitPrice, draft, legs, entry: quote.price, touch },
    ctx: { last, touch, decimals: priceDecimals },
    label: quote.label,
    reason,
    rungs: rungs.map((r) => r.price),
    apply: applyDesigned,
    // the hotkey path: same submit, and it says why when blocked
    submit: () => setHotkeySubmit(Date.now()),
  });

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
    designer.end();
    if (route === "single") return sendSingle();
    setFlight({ clientId: "", venue: market.venue, phase: "sending", since: Date.now(), describe, label: quote.label, requested: quote.size });
    try {
      await (route === "batch" ? sendScale() : sendAlgo());
    } catch (e) {
      onError(toErrorDto(e));
    } finally {
      settle();
    }
  }

  async function sendSingle() {
    // one clientId per click: the venue (and orderStatus) dedupe on it
    const order = buildOrder(crypto.randomUUID());
    const sent: Flight = { clientId: order.clientId, venue: market.venue, phase: "sending", since: Date.now(), describe, label: quote.label, requested: quote.size };
    setFlight(sent);
    const [bid, ask] = [book?.bids[0]?.price, book?.asks[0]?.price];
    noteSubmit(order.clientId, {
      venue: market.venue,
      market: { venue: market.venue, symbol: market.symbol },
      side: isLong ? "buy" : "sell",
      preMid: bid && ask ? (bid + ask) / 2 : undefined,
      preMark: ticker?.mark,
    });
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

  /** Scale: every rung in one placeOrders call; unconfirmed rungs are checked once, never re-sent. */
  async function sendScale() {
    const orders = rungs.map((r) => limitRequest(r.price, r.size));
    const ids = orders.map((o) => o.clientId);
    const batch = summarizeBatch(await source.placeOrders(market.venue, orders), ids);
    const checks = await Promise.allSettled(batch.unknownIds.map((clientId) => source.orderStatus(market.venue, clientId)));
    const landed = checks.filter((c) => c.status === "fulfilled" && c.value).length;
    const unconfirmed = checks.filter((c) => c.status === "rejected").length;
    const placed = batch.placed + landed;
    if (placed === 0 && unconfirmed === 0 && batch.firstError) return onError(batch.firstError);
    const failed = orders.length - placed - unconfirmed;
    const parts = [`Scale: ${placed} / ${orders.length} placed · ${describe}`];
    if (failed > 0) parts.push(`${failed} failed${batch.firstError ? ` (${batch.firstError.message})` : ""}`);
    if (unconfirmed > 0) parts.push(`${unconfirmed} unconfirmed: check Open orders before placing again`);
    const level = placed === orders.length ? "success" : "warning";
    toast[level](parts.join(". "), level === "warning" ? { duration: Infinity } : undefined);
  }

  async function sendAlgo() {
    await source.algoStart({
      venue: market.venue,
      symbol: market.symbol,
      side: isLong ? "buy" : "sell",
      size: decimal(quote.size, stepDecimals(lot, 6)),
      reduceOnly,
      kind: algoKind(type, draft),
    });
    toast.success(`Started ${describe}. Track it in the Algos widget.`);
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
    if (result.status === "filled" || result.status === "partially_filled") {
      playFill();
      record(result);
    }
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
  function orderKind(): OrderRequest["kind"] {
    switch (type) {
      case "limit":
      case "click":
        return { type: "limit", price: decimal(limitPrice, priceDecimals), tif: draft.postOnly ? "post_only" : "gtc" };
      case "stop_limit":
        return { type: "stop", triggerPrice: decimal(Number(draft.trigger), priceDecimals), limitPrice: decimal(Number(draft.stopLimit), priceDecimals) };
      case "stop_market":
        return { type: "stop", triggerPrice: decimal(Number(draft.trigger), priceDecimals), limitPrice: null };
      default:
        return { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS };
    }
  }

  /** One Scale rung: its own client id, the ticket's side, reduce, leverage and post-only. */
  function limitRequest(price: number, size: number): OrderRequest {
    return {
      clientId: crypto.randomUUID(),
      symbol: market.symbol,
      side: isLong ? "buy" : "sell",
      kind: { type: "limit", price: decimal(price, priceDecimals), tif: draft.postOnly ? "post_only" : "gtc" },
      size: { unit: "base", value: decimal(size, stepDecimals(lot, 6)) },
      reduceOnly,
      leverage,
    };
  }

  function buildOrder(clientId: string): OrderRequest {
    const kind = orderKind();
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
          : { kind: "perp", notional: quote.size * quote.price, leverage: reviewLeverage(type, leverage), reduceOnly },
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

  /** Derived base size: floored to the lot so it can be sent as is. */
  const toBase = (n: number) => (market.lot ? String(floorToStep(n, market.lot)) : trim(n));
  const sizePct = available > 0 ? Math.min(100, (quote.cost / available) * 100) : 0;
  // nothing to size against: a slider that snaps back to 0 reads as broken
  const canSlide = available > 0 && quote.price > 0;
  const setSizePct = (pct: number) => {
    if (quote.price <= 0) return;
    const notional = (available * pct) / 100 / (1 / leverage + TAKER_FEE);
    setSizeInput(unit === "base" ? toBase(notional / quote.price) : trim(notional, USD_DECIMALS));
  };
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
    if (n > 0 && quote.price > 0) setSizeInput(unit === "base" ? trim(n * quote.price, USD_DECIMALS) : toBase(n / quote.price));
    setUnit(unit === "base" ? "usd" : "base");
  };

  const sidePrice = (long: boolean) => {
    if (isPrediction) return last > 0 ? formatCents(long ? last : 1 - last) : "—";
    const p = (long ? book?.asks[0]?.price : book?.bids[0]?.price) ?? last;
    return p > 0 ? formatNumber(p, market.decimals) : "—";
  };
  const addAmount = (usd: number) => setAmountInput(trim((Number(amountInput) || 0) + usd, 2));
  const maxAmount = () => setAmountInput(String(floorToStep(Math.max(0, available), 0.01)));
  const canTrade = wallet.kind === "key";
  const sizeLabel = type === "click" ? "Size each" : isSplit(type) ? "Total size" : "Size";
  const touchName = isLong ? "Best bid" : "Best ask";
  /** Best Bid/Ask: rest at the touch on your own side, post-only so it never takes. */
  const restAtTouch = () => {
    if (!(touch > 0)) return;
    setLimit({ marketId: market.id, value: decimal(touch, priceDecimals) });
    patchDraft({ postOnly: true });
  };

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

      {!isPrediction && <TypeMenu value={orderType} onChange={setOrderType} />}

      {type === "limit" && (
        <AmountField
          id={`${id}-price`}
          label="Limit price"
          value={limit.marketId === market.id ? limit.value : ""}
          placeholder={last ? formatNumber(last, market.decimals) : "0"}
          onChange={(v) => setLimit({ marketId: market.id, value: v })}
          step={market.tick}
          decimals={priceDecimals}
          suffix={<span className="text-muted-foreground">USD</span>}
          chips={[{ label: touchName, onClick: restAtTouch }]}
        />
      )}

      {!isPrediction && <AdvancedFields id={id} type={type} draft={draft} onChange={patchDraft} priceDecimals={priceDecimals} />}

      {isPrediction ? (
        <AmountField
          id={`${id}-amount`}
          label="Amount"
          aside={canTrade && availableUsd !== undefined ? `Available ${formatUsd(available)}` : undefined}
          value={amountInput}
          placeholder="0.00"
          onChange={setAmountInput}
          step={USD_STEP}
          decimals={USD_DECIMALS}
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
            label={sizeLabel}
            aside={canTrade && availableUsd !== undefined ? `Available ${formatUsd(available)}` : undefined}
            value={sizeInput}
            placeholder="0"
            onChange={setSizeInput}
            step={unit === "base" ? lot : USD_STEP}
            decimals={unit === "base" ? lotDecimals : USD_DECIMALS}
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
            value={[dragPct ?? sizePct]}
            disabled={!canSlide}
            onValueChange={([pct]) => {
              setDragPct(pct);
              setSizePct(pct);
            }}
            onValueCommit={() => setDragPct(null)}
            max={100}
            step={1}
            thumbTabIndex={-1}
          />
          <div className="flex flex-wrap items-center justify-between gap-3">
            {/* algos trade at the venue's current leverage (AlgoSpec carries none) */}
            {route === "algo" ? (
              <span className="text-[11px] text-muted-foreground">Venue leverage</span>
            ) : (
              <div className="flex items-center gap-2">
                <Label htmlFor={`${id}-lev`} className="text-[12px] font-normal text-muted-foreground">
                  Leverage
                </Label>
                <LeverageField id={`${id}-lev`} value={leverage} max={market.maxLeverage} symbol={market.symbol} onChange={setLeverage} />
              </div>
            )}
            <div className="flex items-center gap-3">
              {supportsPostOnly(type) && <CheckField id={`${id}-post`} label="Post" checked={draft.postOnly} onChange={(postOnly) => patchDraft({ postOnly })} />}
              <CheckField id={`${id}-reduce`} label="Reduce only" checked={reduceOnly} onChange={setReduceOnly} />
            </div>
          </div>
          <LadderPreview rungs={rungs} decimals={market.decimals} symbol={market.symbol} />
          {!reduceOnly && supportsTpsl(type) && (
            <TpslSection id={id} draft={tpsl} onChange={setTpsl} entry={quote.price} side={perpSide} decimals={priceDecimals} errors={tpslErrors}>
              <RiskSizing id={`${id}-risk`} entry={quote.price} available={available} lot={lot} symbol={market.symbol} priceDecimals={priceDecimals} onApply={applyRiskSize} />
            </TpslSection>
          )}
        </>
      )}

      <dl className="flex flex-col gap-2 rounded-control bg-background/40 p-3">
        {isPrediction
          ? venueQuote && <PredictionQuotePreview quote={venueQuote} />
          : quote.rows.map(([k, v]) => (
              <div key={k} className="flex items-baseline justify-between">
                <dt className="text-muted-foreground">{k}</dt>
                <dd className="font-mono tabular-nums">{v}</dd>
              </div>
            ))}
        {isPrediction && <p className="pt-1 text-[11px] text-faint">Fills at current ask · custodial via Jupiter</p>}
      </dl>
      <PreTradeCheck market={market} side={isLong ? "buy" : "sell"} size={quote.size} price={quote.price} leverage={reviewLeverage(type, leverage)} />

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
          <>
            {wallet.kind === "key" && availableUsd !== undefined && available <= 0 && isPerpVenue(market.venue) && (
              <FundVenueCta venue={market.venue} />
            )}
            <SubmitButton reason={reason} flight={flight} isLong={isLong} label={quote.label} onSubmit={submit} />
          </>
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
              <dd>{typeLabel(type)}</dd>
            </div>
            {!isPrediction && route !== "algo" && (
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
        <Button className="skeuo h-11 w-full rounded-control text-[13px] font-semibold" onClick={() => openFunds("pacifica", "deposit")}>
          Deposit to Pacifica
        </Button>
        <p className="text-center text-[11px] text-muted-foreground">Pacifica needs USDC collateral first (min 10 USDC).</p>
      </div>
    );
  }
  return <p className="text-center text-[12px] text-muted-foreground">{VENUE_LABEL[venue]} account isn't set up yet.</p>;
}

/** Venue has nothing to trade with: move wallet funds in without leaving the ticket. */
function FundVenueCta({ venue }: { venue: "phoenix" | "pacifica" }) {
  const walletUsdc = useAccount((s) => s.walletBalances?.usdc);
  return (
    <div className="flex items-center gap-2 rounded-control bg-panel-2 px-3 py-2 text-[12px]">
      <span className="min-w-0 flex-1 text-muted-foreground">
        No funds on {VENUE_LABEL[venue]}.
        {walletUsdc !== undefined && walletUsdc > 0 && <> Wallet has {formatUsd(walletUsdc)} USDC.</>}
      </span>
      <Button size="sm" variant="secondary" onClick={() => openFunds(venue, "deposit")}>
        Deposit
      </Button>
    </div>
  );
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
  applyChartPrice: (target: Market, price: number, nonce: number) => void;
  placePresetOrder: (presetIndex: number, nonce: number) => void;
}) {
  const intent = useUi((s) => s.ticketIntent);
  const seen = useRef(intent?.nonce);
  const { id, config, link, market, setIsLong, applyChartPrice, placePresetOrder } = p;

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
    applyChartPrice(target, intent.price, intent.nonce);
  }, [intent, id, config, link, market, setIsLong, applyChartPrice, placePresetOrder]);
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

const orderTicket: WidgetModule<Config> = {
  type: "order-ticket",
  title: "Order ticket",
  group: "Place trades",
  usesMarket: true,
  supports: () => true,
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" } },
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 10 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Pick the market from the header. B / S switch side, ⌘↵ submits.</p>,
  View: ({ id, config, market }) => {
    const resolved = market.venue === "merged" ? undefined : findMarket(market);
    if (!resolved) return <WidgetEmpty message="Pick a single-venue market to trade." />;
    if (resolved.kind === "spot") return <SpotTicket id={id} market={resolved} />;
    return <Ticket id={id} config={config} market={resolved} />;
  },
};

export default orderTicket;
