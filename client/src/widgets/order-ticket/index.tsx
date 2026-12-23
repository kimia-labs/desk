import { useEffect, useEffectEvent, useRef, useState, type KeyboardEvent } from "react";
import { toast } from "sonner";
import { motion } from "motion/react";
import { IconArrowsExchange, IconLoader2 } from "@tabler/icons-react";
import { CoinIcon } from "@/components/market";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Slider } from "@/components/ui/slider";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { playFill } from "@/lib/sound";
import { WidgetEmpty } from "@/board/WidgetStates";
import { formatCents, formatNumber, formatUsd } from "@/lib/format";
import { isTyping } from "@/lib/hotkeys";
import { authorize } from "@/lib/touchId";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { isVenueSpot } from "@/lib/venueSpot";
import { BETA_CODE, PHOENIX_RENT_NOTE, activatePhoenix, approvePacificaKey } from "@/lib/venueSetup";
import { HyperliquidKey } from "@/components/HyperliquidKey";
import { PacificaBetaCode } from "@/components/PacificaBetaCode";
import { VENUE_LABEL, type ErrorDto, type Market, type MarketRef, type OrderAnswer, type OrderRequest, type Side } from "@/model";
import {
  availableFor,
  DEFAULT_LOT,
  PREDICT_MIN_USD,
  decimal,
  exitWarning,
  findReducible,
  floorToStep,
  insufficient,
  leverageError,
  marginFor,
  minOrderSize,
  minOrderText,
  needsReview,
  priceError,
  sizeError,
  stepDecimals,
  validateTpsl,
  wireTpsl,
  type PerpSide,
} from "@/lib/trading";
import { feeOf } from "@/lib/pairs";
import { UNKNOWN_LOT, isUnconfirmed, leverageOn, peersOf, routeText, sizeText, splitReport, type Route, type RouteLeg } from "@/lib/bestVenue";
import { source, toErrorDto } from "@/data/source";
import { tickerSub, useSubs } from "@/data/connect";
import { useAccount, usePositions } from "@/store/account";
import { useBoards, useWidgetLink, type LinkColor } from "@/store/boards";
import { useMarginMode } from "@/store/marginMode";
import { STALE_AFTER_MS, findMarket, resolveMarkets, useMarket } from "@/store/market";
import { announce, checkFlight, holdUnconfirmed, isLocked, lock, lockKey, setFlight, unlock, useFlights, type Flight } from "@/store/flights";
import { noteSubmit } from "@/store/journal";
import { useSession } from "@/store/session";
import { marketSlippageBps, useSettings } from "@/store/settings";
import { hasFunds, openFunds, useUi, type VenueGate } from "@/store/ui";
import type { WidgetModule } from "@/widgets/types";
import { AdvancedFields, LadderPreview } from "./AdvancedFields";
import { AmountField, CheckField, Segmented } from "./fields";
import { BestVenue, routeRows } from "./bestVenue";
import { sendRoute, type SentLeg } from "./bestVenue/send";
import { useVenues } from "./bestVenue/useVenues";
import {
  DEFAULT_DRAFT,
  TYPE_INFO,
  algoKind,
  draftError,
  isSplit,
  isVenueTwap,
  isStop,
  placesAtPrice,
  ladderAverage,
  ladderFor,
  reviewLeverage,
  rungError,
  previewRows,
  summarizeBatch,
  supportsPostOnly,
  supportsTpsl,
  typeLabel,
  typedPriceWarning,
  type AdvancedDraft,
  type TicketType,
} from "./orderTypes";
import { carryOver } from "./carryOver";
import type { DesignerInputs } from "./designerDraft";
import { KeyFigures, splitKeyRows } from "./KeyFigures";
import { liqAfter, liqText } from "./liq";
import { RiskSizing } from "./RiskSizing";
import { marginNote, sizeByRisk, type RiskDraft } from "./riskSize";
import { LeverageNotes, LeverageSetting, LeverageWarning } from "./LeverageField";
import { leverageChanges, leverageText, sentLeverage, ticketLeverage, useVenueLeverage, type LeveragePick } from "./leverage";
import { NetExposureLine } from "./NetExposureLine";
import { EMPTY_TPSL, TpslSection, clearTpslLegs, resolveLegs, tpslReviewRows, type TpslLegs } from "./TpslSection";
import { TypeMenu } from "./TypeMenu";
import { useDesignerDraft } from "./useDesignerDraft";
import { PredictionQuotePreview, predictionQuoteRows, usePredictionQuote } from "./predictionQuote";
import { PreTradeCheck } from "./preTrade";
import { SpotTicket } from "./spot";
import { MarginModeField } from "./MarginModeField";
import { VenueSpotTicket } from "./VenueSpotTicket";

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

/** A size-preset or best-price hotkey under way. It decides what is sent; what is typed in the ticket stays as it is. */
type HotkeyOrder = { isLong: boolean; size: string; unit: "base" | "usd"; /** Limit at this price, post-only; none = at market. */ limit?: number };

const STILL_CHECKING_MS = 10_000;
const SUBMIT_LONG = "bg-pos text-neutral-950";
const SUBMIT_SHORT = "bg-neg text-neutral-950";
const USD_STEP = 1;
const USD_DECIMALS = 2;
const SIZE_PCT_CHIPS = [25, 50, 75, 100];
const trim = (n: number, decimals = 4) => String(Number(n.toFixed(decimals)));

/** Gate the venue's refusal puts on it for this session. */
function gateOf(err: ErrorDto): VenueGate | null {
  if (err.kind === "rejected" && err.code === BETA_CODE) return "beta_required";
  return err.kind === "geo_blocked" || err.kind === "not_onboarded" ? err.kind : null;
}

/** `isMerged`: no venue picked. `market` then only sizes and prices the inputs, and the order goes to the best venue. */
function Ticket({ id, config, market, isMerged }: { id: string; config: Config; market: Market; isMerged: boolean }) {
  const isPrediction = market.kind === "prediction";
  const link = useWidgetLink(id);
  const wallet = useAccount((s) => s.wallet);
  const availableOn = (m: Market) => availableFor(useAccount.getState().desk?.venues.find((v) => v.venue === m.venue), m.symbol);
  const availableUsd = useAccount(() => {
    if (!isMerged) return availableOn(market);
    const known = peersOf(market, useMarket.getState().markets).flatMap((m) => availableOn(m) ?? []);
    return known.length ? Math.max(...known) : undefined;
  });
  const available = availableUsd ?? 0;
  const positions = usePositions();
  useSubs([tickerSub(market), { type: "book", venue: market.venue, symbol: market.symbol, depth: 1 }]);
  const feed = useMarket((s) => s.feeds[market.venue]);
  const ticker = useMarket((s) => s.tickers[market.id]);
  const book = useMarket((s) => s.books[market.id]);
  // Known up front: an unlinked account has $0, so no order would ever get far enough to be refused.
  const isUnlinked = market.venue === "hyperliquid" && wallet.kind === "key" && !wallet.hyperliquid;
  const gate = useUi((s) => (isMerged ? undefined : isUnlinked ? "not_onboarded" : s.venueGates[market.venue]));
  const confirmOrders = useSettings((s) => s.confirmOrders);
  const largeOrderPct = useSettings((s) => s.largeOrderPct);
  const sizePresets = useSettings((s) => s.sizePresets);
  const maxSlippageBps = useSettings((s) => s.maxSlippageBps);
  const now = useNow();

  const [typedLong, setIsLong] = useState(true);
  /** Thumb position while dragging: the size is floored to the lot, so the derived % lags and jumps. */
  const [dragPct, setDragPct] = useState<number | null>(null);
  const [orderType, setOrderType] = useState<TicketType>("market");
  const [draft, setDraft] = useState<AdvancedDraft>(DEFAULT_DRAFT);
  const patchDraft = (patch: Partial<AdvancedDraft>) => setDraft((d) => ({ ...d, ...patch }));
  // limit price belongs to one market; switching market shows an empty field
  const [limit, setLimit] = useState({ marketId: "", value: "" });
  const [sizeInput, setSizeInput] = useState("");
  const [unit, setUnit] = useState<"base" | "usd">("base");
  // the trader's own pick belongs to one market; without one the venue's setting stands
  const [pick, setPick] = useState<LeveragePick>();
  const [reduceOnly, setReduceOnly] = useState(false);
  // size typed as an amount, or worked out from the risk and the stop-loss
  const [sizeBy, setSizeBy] = useState<"amount" | "risk">("amount");
  const [risk, setRisk] = useState<RiskDraft>({ input: "", unit: "usd" });
  const [amountInput, setAmountInput] = useState("");
  const [tpsl, setTpsl] = useState(EMPTY_TPSL);
  // open review; pct set when the large-order guard opened it
  const [review, setReview] = useState<{ pct?: number; route?: Route } | null>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);
  // One order at a time. "checking" = venue never confirmed (ErrorDto unknown): it may have
  // landed, so the ticket stays locked until orderStatus settles it. Never auto-retried.
  const key = lockKey(id, wallet.pubkey);
  const held = useFlights((s) => s.locks[key]);
  const flight = held?.flight ?? null;
  const [busyUntil, setBusyUntil] = useState(0);
  const venueLeverage = useVenueLeverage(market, !isPrediction && wallet.kind === "key", held === undefined);
  const marginMode = useMarginMode([market], !isPrediction && wallet.kind === "key");
  const lev = ticketLeverage(market, venueLeverage, pick?.marketId === market.id ? pick.value : undefined, reduceOnly);
  const leverage = lev.value;
  // nonce of the hotkey order to submit once its size/side/type state has rendered
  const [hotkeySubmit, setHotkeySubmit] = useState(0);
  const [hotkey, setHotkey] = useState<HotkeyOrder | null>(null);
  const closeReview = () => {
    setReview(null);
    setHotkey(null);
  };

  const [shownMarket, setShownMarket] = useState(market);
  /** trigger picked on a chart of another market, filled in once the ticket gets there */
  const [stopPick, setStopPick] = useState<{ marketId: string; trigger: string } | null>(null);
  if (shownMarket.id !== market.id) {
    setShownMarket(market);
    const kept = carryOver(shownMarket, market, { sizeInput, unit, draft, tpsl });
    setSizeInput(kept.sizeInput);
    setDraft(stopPick?.marketId === market.id ? { ...kept.draft, trigger: stopPick.trigger } : kept.draft);
    setStopPick(null);
    setTpsl(kept.tpsl);
    closeReview();
  }

  const applyPreset = (value: number) => {
    setUnit(sizePresets.unit);
    setSizeInput(String(value));
  };
  const placePresetOrder = (presetIndex: number, side: Side | undefined, nonce: number) => {
    if (isPrediction) return void toast.error("Hotkey orders trade perps only");
    const value = sizePresets.values[presetIndex];
    if (value === undefined) return void toast.error(`Size preset ${presetIndex + 1} isn't set`);
    setHotkey({ isLong: side === "long", size: String(value), unit: sizePresets.unit });
    setHotkeySubmit(nonce);
  };

  /** The ticket's own size, resting at the best price of its side as it is now. */
  const placeAtBest = (side: Side | undefined, nonce: number) => {
    if (isPrediction) return void toast.error("Hotkey orders trade perps only");
    if (isMerged) return void toast.error("Pick one venue for a limit order");
    if (sizeBy === "risk") return void toast.error("Set the ticket to size by amount to use this hotkey");
    const best = (side === "long" ? book?.bids : book?.asks)?.[0]?.price;
    if (!best || Date.now() - (book?.updatedAt ?? 0) > STALE_AFTER_MS) return void toast.error("Waiting for a live price");
    setHotkey({ isLong: side === "long", size: sizeInput, unit, limit: best });
    setHotkeySubmit(nonce);
  };

  const applyPrice = (target: Market, price: number, canPlace: boolean, nonce: number) => {
    setLimit({ marketId: target.id, value: decimal(price, stepDecimals(target.tick, target.decimals)) });
    if (!placesAtPrice(orderType, canPlace)) return setOrderType("limit");
    if (draft.clickSide !== "auto") setIsLong(draft.clickSide === "buy");
    setHotkeySubmit(nonce);
  };

  const applyStop = (target: Market, price: number) => {
    const trigger = decimal(price, stepDecimals(target.tick, target.decimals));
    setOrderType("stop_market");
    patchDraft({ trigger });
    setStopPick(target.id === market.id ? null : { marketId: target.id, trigger });
  };

  useTicketIntent({ id, config, link, market, setIsLong, setReduceOnly, applyPrice, applyStop, placePresetOrder, placeAtBest });

  const typedType: TicketType = isPrediction ? "market" : orderType;
  // from here on: the order that goes out, which a hotkey order replaces for one send
  const type: TicketType = hotkey ? (hotkey.limit ? "limit" : "market") : typedType;
  const isLong = hotkey ? hotkey.isLong : typedLong;
  const canSizeByRisk = !isPrediction && !reduceOnly && supportsTpsl(typedType);
  const isByRisk = !hotkey && canSizeByRisk && sizeBy === "risk";
  const sizeUnit = hotkey ? hotkey.unit : isByRisk ? "base" : unit;
  const route = TYPE_INFO[type].route;
  const isPostOnly = hotkey?.limit ? true : draft.postOnly;
  const limitPrice = hotkey?.limit ?? (limit.marketId === market.id ? Number(limit.value) || 0 : 0);
  const onVenueTwap = isVenueTwap(type, draft, market.venue);
  // an algo's orders name no leverage: isolated on Phoenix that means the full value as margin
  const isFullMargin = route === "algo" && market.venue === "phoenix" && marginMode === "isolated";
  const usedLeverage = isFullMargin ? 1 : leverage;
  /** What the order goes out at, for the isolated estimate; undefined = not known. */
  const knownLeverage = isFullMargin ? 1 : route === "algo" ? venueLeverage : lev.isKnown ? leverage : undefined;
  const last = ticker?.last ?? 0;
  const venueQuote = usePredictionQuote(market.symbol, isLong ? "yes" : "no", Number(amountInput) || 0, isPrediction);
  const lot = market.lot ?? DEFAULT_LOT;
  // unknown lot: any precision (the venue decides)
  const lotDecimals = market.lot ? stepDecimals(market.lot, 0) : undefined;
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

  const reference = referencePrice();
  const equityUsd = useAccount((s) => s.desk?.venues.find((v) => v.venue === market.venue)?.equityUsd);
  const risked = isByRisk
    ? sizeByRisk({ draft: risk, equityUsd, entry: reference, stop: resolveLegs(tpsl, reference, isLong ? "long" : "short").stopLoss?.trigger, lot, feeRate: feeOf(market), symbol: market.symbol })
    : null;
  const sizeNum = risked ? risked.size : Number(hotkey ? hotkey.size : sizeInput) || 0;
  /** What the venue values the order at, on the low side, for its minimum. */
  function minimumPrice(): number {
    if (type === "scale") return Math.min(Number(draft.priceA) || 0, Number(draft.priceB) || 0);
    return TYPE_INFO[type].group === "Market" ? Math.min(reference, ticker?.mark || Infinity) : reference;
  }
  // closing is never held to the dollar minimum here: the venue decides
  const minOrder = minOrderSize(market, reduceOnly ? 0 : minimumPrice());
  /** The size as asked for; the best venue cuts it to its own size step. */
  const askedSize = sizeUnit === "base" ? sizeNum : reference > 0 ? sizeNum / reference : 0;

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
    // a USD size is cut to whole size steps, so what shows is what is sent
    const size = sizeUnit === "base" ? sizeNum : floorToStep(askedSize, market.lot ?? UNKNOWN_LOT);
    rungs = ladderFor(type, draft, { side: orderSide, size, quote: touch, tick: market.tick, lot, minOrder, venue: market.venue });
    const price = ladderAverage(rungs) || reference;
    const notional = size * price;
    const fee = notional * feeOf(market);
    const margin = reduceOnly ? 0 : marginFor(notional, usedLeverage);
    const verb = route === "single" ? "" : `${TYPE_INFO[type].name} `;
    quote = {
      side,
      price,
      size,
      cost: margin + fee,
      fee,
      label: `${verb}${isLong ? "Long" : "Short"}${size > 0 ? ` ${sizeText(size, market)}` : ""} ${market.symbol}`,
      rows: [
        [rungs.length ? "Avg price" : "Est. entry", price > 0 ? formatNumber(price, market.decimals) : "—"],
        ...previewRows(type, draft, { size, lot, quote: touch, side: orderSide, symbol: market.symbol, decimals: market.decimals, venue: market.venue }),
        ["Order value", formatUsd(notional)],
        ...(type === "market" ? [["Max slippage", `${formatNumber(maxSlippageBps / 100)}%`] as [string, string]] : []),
        ["Est. liq.", reduceOnly ? "—" : liqText(market, isLong ? "long" : "short", size, price, fee, knownLeverage)],
        ["Fee", formatUsd(fee)],
        ["Margin req.", formatUsd(margin)],
      ],
    };
  }

  const perpSide: PerpSide = isLong ? "long" : "short";
  const priceDecimals = stepDecimals(market.tick, market.decimals);
  // typed legs count while collapsed too: the header names them
  const hasTpsl = !isPrediction && !reduceOnly && supportsTpsl(type);
  const legs: TpslLegs = hasTpsl ? resolveLegs(tpsl, quote.price, perpSide) : {};
  const tpslErrors = validateTpsl({ entry: quote.price, side: perpSide, ...legs });
  const tpslError = tpslErrors.takeProfit ?? tpslErrors.stopLoss;
  const tpslRows = tpslReviewRows(legs, market.decimals);

  const reducible = isPrediction ? -1 : findReducible(positions, market, quote.side);
  const venues = useVenues(
    market,
    { side: perpSide, size: askedSize, leverage, setLeverage: lev.toSend, reduceOnly, slippageBps: marketSlippageBps(), ...legs },
    !isPrediction && type === "market" && (isMerged || askedSize > 0),
  );
  // a venue row the trader clicked; a row of another coin's market no longer counts
  const [pickedId, setPickedId] = useState<string | null>(null);
  const picked = venues?.rows.find((r) => r.market.id === pickedId && (isMerged || r.market.id !== market.id));
  const isRouted = isMerged || !!picked;
  /** Where the pinned button sends when it isn't the ticket's own venue. Never falls back from a picked venue to another. */
  const pinned = picked ? picked.route : isMerged ? venues?.best : undefined;
  const routed = picked?.market ?? pinned?.legs[0].market ?? market;
  const changesFor = (targets: Market[]) => (route === "algo" ? [] : leverageChanges(targets, market, positions, venueLeverage, lev.toSend));
  const targets = isRouted ? (pinned?.legs.map((l) => l.market) ?? []) : [market];
  const routeBlock = routeReason();
  const reason = isRouted ? (routeBlock ?? pinnedReason()) : blockReason();

  /** Why no venue can be sent to now; what only one venue lacks shows on its own row. */
  function routeReason(): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (busyUntil > now) return `Busy, retrying in ${Math.ceil((busyUntil - now) / 1000)}s`;
    if (type !== "market") return "Pick one venue for this order type";
    if (askedSize <= 0) return risked?.problem ?? "Enter a size";
    // a USD size is turned into coins at this market's price
    if (sizeUnit === "usd" && now - (book?.updatedAt ?? 0) > STALE_AFTER_MS) return `No live ${VENUE_LABEL[market.venue]} price for a USD size`;
    return tpslError ?? null;
  }

  function pinnedReason(): string | null {
    if (pinned) return null;
    if (picked) return `${VENUE_LABEL[picked.market.venue]}: ${picked.reason}`;
    return venues?.split ? "Only the split can take this size" : "No venue can take this order";
  }

  function blockReason(): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (feed.status !== "live") return `${VENUE_LABEL[market.venue]} not connected`;
    // ticket only buys predictions; perps may still reduce
    if (gate === "geo_blocked" && (isPrediction || !reduceOnly)) return isPrediction ? "Buying not available in your region" : "Not available in your region";
    if (busyUntil > now) return `Busy, retrying in ${Math.ceil((busyUntil - now) / 1000)}s`;
    if (type === "click" && limitPrice <= 0) return "Right-click the chart to place";
    if (type === "limit" && limitPrice <= 0) return "Enter a limit price";
    if (isStop(type) && market.venue === "phoenix") return "Phoenix has no stop orders";
    if (isPrediction ? quote.size <= 0 : sizeNum <= 0) return isPrediction ? "Enter an amount" : (risked?.problem ?? "Enter a size");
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

  /** Size on lot and above the minimum, typed prices on tick, leverage in range. */
  function perpInputError(): string | null {
    if (askedSize <= 0) return "Waiting for a price";
    if (quote.size < minOrder) return minOrderText(minOrder, market.symbol, reference);
    const sizeProblem = sizeError(quote.size, { minOrder, lot: market.lot, symbol: market.symbol });
    if (sizeProblem) return sizeProblem;
    const priceProblem = typedPrices().map(([name, price]) => priceError(price, market.tick, name)).find((e) => e !== null);
    if (priceProblem) return priceProblem;
    return lev.toSend === undefined ? null : leverageError(lev.toSend, market.maxLeverage);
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
    isEnabled: !isPrediction && !isMerged,
    inputs: { type: typedType, isLong: typedLong, limit: limit.marketId === market.id ? limit.value : "", draft, tpsl },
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

  /** Off-market prices typed on purpose are fine, but never go out on one keypress. */
  const typedNote = isPrediction ? null : typedPriceWarning(type, draft, { side: isLong ? "buy" : "sell", limitPrice, taker: takerTop ?? last, last });
  const exitNote = (route?: Route) => {
    if (!legs.takeProfit && !legs.stopLoss) return null;
    const parts = route?.legs ?? [{ market, size: quote.size, fill: quote.price, feeUsd: quote.fee }];
    return exitWarning({ side: perpSide, price: quote.price, liqs: parts.map((l) => liqAfter(l.market, perpSide, l.size, l.fill, l.feeUsd, route ? sentLeverage(l.market, route.input) : knownLeverage)), ...legs });
  };
  const noteFor = (route?: Route) => [typedNote, exitNote(route)].filter(Boolean).join(". ") || null;
  const priceNote = noteFor(review?.route ?? (isRouted ? pinned : undefined));

  /** The order landed: a second ⌘↵ must not send it again. Click mode sends one order per chart click, so its size stays. */
  const clearSentSize = (isStopCleared = false) => {
    if (hotkey || type === "click") return;
    // without its stop a risk size is gone; with it, the risk has to go
    if (isByRisk && !isStopCleared) setRisk((r) => ({ ...r, input: "" }));
    setSizeInput((now) => (now === sizeInput ? "" : now));
    setAmountInput((now) => (now === amountInput ? "" : now));
  };
  const onLanded = (result: OrderAnswer) => {
    // a message on a fill = the venue didn't take an exit: keep it typed
    const isTaken = !hotkey && !result.message;
    if (isTaken) setTpsl(clearTpslLegs);
    clearSentSize(isTaken);
  };
  const formatFill = (price: number) => (isPrediction ? formatCents(price) : `$${formatNumber(price, market.decimals)}`);
  const newFlight = (f: Pick<Flight, "clientId" | "venue" | "describe" | "label" | "requested">): Flight => ({
    ...f, phase: "sending", since: Date.now(), price: quote.price, formatPrice: formatFill, onLanded,
  });

  async function execute() {
    if (reason || !lock(key)) return;
    closeReview();
    const approved = await authorize(isPrediction ? `${describe} · ${market.name}` : describe).catch(() => false);
    if (!approved) {
      unlock(key);
      toast.info("Touch ID cancelled");
      return;
    }
    if (!hotkey) designer.end();
    if (route === "single") return sendSingle();
    setFlight(key, newFlight({ clientId: "", venue: market.venue, describe, label: quote.label, requested: quote.size }));
    try {
      await (route === "batch" ? sendScale() : sendAlgo());
    } catch (e) {
      onError(toErrorDto(e));
    } finally {
      unlock(key);
    }
  }

  const routeVerb = isLong ? "Long" : "Short";
  const legLabel = ({ market: m, size }: RouteLeg) => `${routeVerb} ${sizeText(size, m)} ${m.symbol}`;
  const legDescribe = (leg: RouteLeg) => `${legLabel(leg)} on ${VENUE_LABEL[leg.market.venue]}`;
  const routeDescribe = (route: Route) =>
    route.legs.length === 1 ? legDescribe(route.legs[0]) : `${routeVerb} ${trim(route.size, 6)} ${market.symbol}: ${routeText(route)}`;

  /** The pinned button on a routed venue, or a split: same guards as the submit button. */
  function submitRoute(route: Route) {
    if (isLocked(key) || routeBlock) return;
    const checks = route.legs.map((l) =>
      needsReview({ kind: "perp", notional: l.size * l.fill, leverage: leverageOn(l.market, route.input), reduceOnly }, availableOn(l.market), { confirmOrders, largeOrderPct }),
    );
    const pcts = checks.flatMap((c) => c.pct ?? []);
    // a split is more than one order, so it is always read before it goes
    if (route.legs.length > 1 || noteFor(route) || checks.some((c) => c.review)) return setReview({ route, pct: pcts.length ? Math.max(...pcts) : undefined });
    void executeRoute(route);
  }

  async function executeRoute(route: Route) {
    if (routeBlock || !lock(key)) return;
    closeReview();
    const isPerLeg = route.legs.length > 1 && useSession.getState().mode.mode !== "session";
    if (!isPerLeg && !(await authorize(routeDescribe(route)).catch(() => false))) {
      unlock(key);
      toast.info("Touch ID cancelled");
      return;
    }
    setFlight(key, newFlight({ clientId: "", venue: market.venue, describe: routeDescribe(route), requested: route.size }));
    settleRoute(route, await sendRoute(route, isPerLeg ? (leg) => authorize(legDescribe(leg)) : undefined));
  }

  function settleRoute(route: Route, sent: SentLeg[]) {
    const flights = sent.map(({ order, outcome: { leg } }) =>
      newFlight({ clientId: order.clientId, venue: leg.market.venue, describe: legDescribe(leg), label: legLabel(leg), requested: leg.size }),
    );
    const [first, ...waiting] = flights.filter((_, i) => isUnconfirmed(sent[i].outcome));
    if (first) holdUnconfirmed(key, { ...first, waiting });
    else unlock(key);

    const outcomes = sent.map((s) => s.outcome);
    if (outcomes.every((o) => "notSent" in o)) {
      const why = outcomes.map((o) => `${VENUE_LABEL[o.leg.market.venue]}: ${"notSent" in o ? o.notSent : ""}`);
      return void toast.error(`Nothing was sent. ${why.join(". ")}.`);
    }
    if (outcomes.length === 1) {
      const [o] = outcomes;
      if ("answer" in o) announce(o.answer, flights[0]);
      else if ("error" in o && !isUnconfirmed(o)) onError(o.error, o.leg.market.venue);
      return;
    }
    for (const o of outcomes) {
      const { venue } = o.leg.market;
      if ("answer" in o) clearGate(venue);
      if ("error" in o && gateOf(o.error)) useUi.getState().setVenueGate(venue, gateOf(o.error));
    }
    const { isDone, text } = splitReport(routeDescribe(route), outcomes);
    toast[isDone ? "success" : "warning"](text, isDone ? undefined : { duration: Infinity });
    if (outcomes.some((o) => "answer" in o && o.answer.filledSize > 0)) playFill();
    if (isDone && !hotkey) setTpsl(clearTpslLegs);
    // the exits stay when a leg is missing: the trader may still place the rest with them. The size doesn't: part of it went
    if (outcomes.some((o) => isUnconfirmed(o) || ("answer" in o && o.answer.filledSize > 0))) clearSentSize(isDone);
  }

  async function sendSingle() {
    // one clientId per click: the venue (and orderStatus) dedupe on it
    const order = buildOrder(crypto.randomUUID());
    const sent = newFlight({ clientId: order.clientId, venue: market.venue, describe, label: quote.label, requested: quote.size });
    setFlight(key, sent);
    const [bid, ask] = [book?.bids[0]?.price, book?.asks[0]?.price];
    noteSubmit(order.clientId, {
      venue: market.venue,
      market: { venue: market.venue, symbol: market.symbol },
      side: isLong ? "buy" : "sell",
      preMid: bid && ask ? (bid + ask) / 2 : undefined,
      preMark: ticker?.mark,
    });
    try {
      announce(await source.placeOrder(market.venue, order, hotkey ? "hotkey" : "ticket"), sent);
      unlock(key);
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") return holdUnconfirmed(key, sent);
      unlock(key);
      onError(err);
    }
  }

  /** Scale: every rung in one placeOrders call; unconfirmed rungs are checked once, never re-sent. */
  async function sendScale() {
    const orders = rungs.map((r) => limitRequest(r.price, r.size));
    const ids = orders.map((o) => o.clientId);
    const batch = summarizeBatch(await source.placeOrders(market.venue, orders, "ticket"), ids);
    const checks = await Promise.allSettled(batch.unknownIds.map((clientId) => source.orderStatus(market.venue, clientId)));
    const landed = checks.filter((c) => c.status === "fulfilled" && c.value).length;
    const unconfirmed = checks.filter((c) => c.status === "rejected").length;
    const placed = batch.placed + landed;
    if (placed === 0 && unconfirmed === 0 && batch.firstError) return onError(batch.firstError);
    if (placed + unconfirmed > 0) clearSentSize();
    const failed = orders.length - placed - unconfirmed;
    const parts = [`Scale: ${placed} / ${orders.length} placed · ${describe}`];
    if (failed > 0) parts.push(`${failed} failed${batch.firstError ? ` (${batch.firstError.message})` : ""}`);
    if (unconfirmed > 0) parts.push(`${unconfirmed} unconfirmed: check Open orders before placing again`);
    const level = placed === orders.length ? "success" : "warning";
    toast[level](parts.join(". "), level === "warning" ? { duration: Infinity } : undefined);
  }

  async function sendAlgo() {
    if (onVenueTwap) {
      await source.venueTwapStart(market.venue, {
        symbol: market.symbol,
        side: isLong ? "buy" : "sell",
        size: sizeText(quote.size, market),
        minutes: Number(draft.minutes),
        reduceOnly,
        randomize: draft.irregular,
      });
      clearSentSize();
      return void toast.success(`Started ${describe}. ${VENUE_LABEL[market.venue]} runs it, also with Desk closed. Track it in the Algos widget.`);
    }
    await source.algoStart({
      venue: market.venue,
      symbol: market.symbol,
      side: isLong ? "buy" : "sell",
      size: sizeText(quote.size, market),
      reduceOnly,
      kind: algoKind(type, draft),
    });
    clearSentSize();
    toast.success(`Started ${describe}. Track it in the Algos widget.`);
  }

  /** The venue answered: whatever gated it this session no longer holds. */
  function clearGate(venue: Market["venue"]) {
    if (useUi.getState().venueGates[venue]) useUi.getState().setVenueGate(venue, null);
  }

  function onError(err: ErrorDto, at: Market["venue"] = market.venue) {
    const venue = VENUE_LABEL[at];
    const newGate = gateOf(err);
    if (newGate) useUi.getState().setVenueGate(at, newGate);
    switch (err.kind) {
      case "rejected":
        if (err.code === BETA_CODE) return toast.info(`${venue} needs a beta access code for this wallet`);
        return toast.error(`Rejected on ${venue}: ${err.message}`, { duration: Infinity });
      case "geo_blocked":
        return toast.error(`${venue}: not available in your region`);
      case "not_onboarded":
        return toast.info(err.message);
      case "rate_limited":
        setBusyUntil(Date.now() + (err.retryAfterMs ?? 5_000));
        return toast.warning(`${venue} is busy. Try again in a moment.`);
      case "signer":
        return toast.info("Touch ID cancelled");
      case "auth":
        return toast.error("Connect a wallet to trade");
      case "unknown":
        clearSentSize();
        return toast.warning(`${describe}: not confirmed. Look for it in Algos and Positions before you place it again.`, { duration: Infinity });
      default:
        return toast.error(`Order failed: ${err.message}`, { duration: Infinity });
    }
  }

  /** Wire order (crates/model OrderRequest): decimal strings. */
  function orderKind(): OrderRequest["kind"] {
    switch (type) {
      case "limit":
      case "click":
        return { type: "limit", price: decimal(limitPrice, priceDecimals), tif: isPostOnly ? "post_only" : "gtc" };
      case "stop_limit":
        return { type: "stop", triggerPrice: decimal(Number(draft.trigger), priceDecimals), limitPrice: decimal(Number(draft.stopLimit), priceDecimals) };
      case "stop_market":
        return { type: "stop", triggerPrice: decimal(Number(draft.trigger), priceDecimals), limitPrice: null };
      default:
        return { type: "market", slippageBps: marketSlippageBps() };
    }
  }

  /** One Scale rung: its own client id, the ticket's side, reduce, leverage and post-only. */
  function limitRequest(price: number, size: number): OrderRequest {
    return {
      clientId: crypto.randomUUID(),
      symbol: market.symbol,
      side: isLong ? "buy" : "sell",
      kind: { type: "limit", price: decimal(price, priceDecimals), tif: draft.postOnly ? "post_only" : "gtc" },
      size: { unit: "base", value: sizeText(size, market) },
      reduceOnly,
      leverage: lev.toSend,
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
      size: { unit: "base", value: sizeText(quote.size, market) },
      reduceOnly,
      leverage: lev.toSend,
      takeProfit: wireTpsl(legs.takeProfit, priceDecimals),
      stopLoss: wireTpsl(legs.stopLoss, priceDecimals),
    };
  }

  function submit() {
    if (isLocked(key) || reason) return;
    if (isRouted) return pinned && submitRoute(pinned);
    if (!review) {
      const r = needsReview(
        isPrediction
          ? { kind: "prediction", amountUsd: Number(amountInput) || 0 }
          : { kind: "perp", notional: quote.size * quote.price, leverage: reviewLeverage(type, leverage, venueLeverage), reduceOnly },
        availableUsd,
        { confirmOrders, largeOrderPct },
      );
      if (r.review || priceNote) return setReview({ pct: r.pct });
    }
    void execute();
  }

  // the hotkey has no button to grey out: say why it didn't go
  const submitFromHotkey = useEffectEvent(() => {
    const blocked = isLocked(key) ? "An order is still in flight" : reason;
    if (blocked) {
      setHotkey(null);
      return void toast.error(blocked);
    }
    submit();
  });
  useEffect(() => {
    if (hotkeySubmit) submitFromHotkey();
  }, [hotkeySubmit]);

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.metaKey && e.key === "Enter") {
      e.preventDefault();
      // a held key must not also confirm the review it just opened
      return e.repeat ? undefined : submit();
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
    const notional = (available * pct) / 100 / (1 / usedLeverage + feeOf(market));
    setSizeInput(unit === "base" ? toBase(notional / quote.price) : trim(notional, USD_DECIMALS));
  };
  const presetChips = sizePresets.values.map((value) => ({
    label: sizePresets.unit === "usd" ? `$${formatNumber(value, stepDecimals(value, 0))}` : `${value} ${market.symbol}`,
    onClick: () => applyPreset(value),
  }));
  const setStop = (trigger: string) => setTpsl((t) => ({ ...t, sl: { ...t.sl, mode: "price", trigger } }));
  const shownStop = tpsl.sl.mode === "price" ? tpsl.sl.trigger : legs.stopLoss ? decimal(legs.stopLoss.trigger, priceDecimals) : "";
  const toggleUnit = () => {
    const n = Number(sizeInput) || 0;
    if (n > 0 && quote.price > 0) setSizeInput(unit === "base" ? trim(n * quote.price, USD_DECIMALS) : toBase(n / quote.price));
    setUnit(unit === "base" ? "usd" : "base");
  };

  const shownRows = pinned ? routeRows(pinned) : quote.rows;
  const reviewTargets = review?.route?.legs.map((l) => l.market) ?? [market];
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
      className="flex h-full scroll-pb-36 flex-col gap-4 overflow-auto p-4 pb-0 text-[12px] outline-none"
    >
      <SideToggle
        id={id}
        label={isPrediction ? "Outcome" : "Side"}
        isLong={typedLong}
        onChange={setIsLong}
        sides={[
          { long: true, word: isPrediction ? "Yes" : "Long", price: sidePrice(true), hint: "B" },
          { long: false, word: isPrediction ? "No" : "Short", price: sidePrice(false), hint: "S" },
        ]}
      />

      {!isPrediction && <TypeMenu value={orderType} onChange={setOrderType} />}

      {typedType === "limit" && (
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

      {!isPrediction && <AdvancedFields id={id} type={typedType} venue={market.venue} draft={draft} onChange={patchDraft} priceDecimals={priceDecimals} />}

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
          {canSizeByRisk && (
            <Segmented
              label="Size by"
              value={sizeBy}
              onChange={(v) => setSizeBy(v as "amount" | "risk")}
              items={[
                { value: "amount", label: "Size by amount" },
                { value: "risk", label: "Size by risk" },
              ]}
            />
          )}
          {risked ? (
            <RiskSizing
              id={id}
              market={market}
              draft={risk}
              onChange={setRisk}
              stop={shownStop}
              onStop={setStop}
              priceDecimals={priceDecimals}
              result={risked}
              note={isRouted ? null : marginNote(quote.cost, availableUsd, leverage)}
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
                {unit === "base" && <CoinIcon symbol={market.symbol} src={market.image} size={16} />}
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
          </>
          )}
          <div className="flex flex-wrap items-center justify-between gap-3">
            {/* algos trade at the venue's current leverage (AlgoSpec carries none) */}
            {route === "algo" ? (
              <span className="text-[11px] text-muted-foreground">Venue leverage</span>
            ) : (
              <LeverageSetting id={id} market={market} lev={lev} hasKey={wallet.kind === "key"} onPick={setPick} />
            )}
            <MarginModeField market={market} mode={marginMode} />
            <div className="flex items-center gap-3">
              {supportsPostOnly(typedType) && <CheckField id={`${id}-post`} label="Post" checked={draft.postOnly} onChange={(postOnly) => patchDraft({ postOnly })} />}
              <CheckField id={`${id}-reduce`} label="Reduce only" checked={reduceOnly} onChange={setReduceOnly} />
            </div>
          </div>
          <LeverageNotes market={market} isAlgo={route === "algo"} lines={changesFor(targets)} />
          <LadderPreview rungs={rungs} decimals={market.decimals} symbol={market.symbol} />
          {!reduceOnly && supportsTpsl(typedType) && (
            <TpslSection id={id} draft={tpsl} onChange={setTpsl} entry={quote.price} side={perpSide} decimals={priceDecimals} errors={tpslErrors} />
          )}
          {market.venue === "hyperliquid" && type !== "market" && (legs.takeProfit ?? legs.stopLoss) && (
            <p className="text-[11px] text-warn">TP / SL start once the whole order fills</p>
          )}
        </>
      )}

      {venues && (
        <BestVenue
          comparison={venues}
          selectedId={picked?.market.id ?? (isMerged ? pinned?.legs[0].market.id : market.id)}
          onSelect={setPickedId}
          blocked={flight ? "An order is still in flight" : routeBlock}
          hasTpsl={!!(legs.takeProfit ?? legs.stopLoss)}
          onSplit={submitRoute}
        />
      )}

      <dl className="flex flex-col gap-2 rounded-control bg-background/40 p-3">
        {isPrediction
          ? venueQuote && <PredictionQuotePreview quote={venueQuote} />
          : splitKeyRows(shownRows).rest.map(([k, v]) => (
              <div key={k} className="flex items-baseline justify-between">
                <dt className="text-muted-foreground">{k}</dt>
                <dd className="tabular-nums">{v}</dd>
              </div>
            ))}
        {isPrediction && <p className="pt-1 text-[11px] text-faint">Fills at current ask · custodial via Jupiter</p>}
      </dl>
      <NetExposureLine market={routed} delta={(isLong ? 1 : -1) * (pinned?.size ?? quote.size)} reduceOnly={reduceOnly} />
      <PreTradeCheck market={routed} side={isLong ? "buy" : "sell"} size={quote.size} price={quote.price} leverage={reviewLeverage(type, leverage, venueLeverage)} />

      {/* pinned: the fields scroll under it; liquidation, fee, margin and the submit button never leave the ticket */}
      <div data-keep-clear className="sticky bottom-0 z-10 -mx-4 mt-auto flex flex-col gap-2 border-t border-line bg-panel px-4 pt-3 pb-4">
        {!isPrediction && <KeyFigures rows={shownRows} />}
        {flight?.phase === "checking" && (
          <CheckingStatus stale={now - flight.since > STILL_CHECKING_MS} refreshing={held?.isChecking ?? false} onRefresh={() => void checkFlight(key)} />
        )}
        {!picked && (gate === "not_onboarded" || gate === "beta_required") && wallet.kind === "key" ? (
          <VenueSetupCta venue={market.venue} beta={gate === "beta_required"} />
        ) : wallet.kind === "none" ? (
          <Button
            variant="secondary"
            size="cta"
            onClick={() => useUi.getState().set({ settingsOpen: true })}
          >
            Connect wallet
          </Button>
        ) : (
          <>
            {wallet.kind === "key" && !isRouted && availableUsd !== undefined && available <= 0 && hasFunds(market.venue) && (
              <FundVenueCta venue={market.venue} />
            )}
            <SubmitButton reason={reason} flight={flight} isLong={isLong} label={pinned ? legDescribe(pinned.legs[0]) : quote.label} onSubmit={submit} />
          </>
        )}
      </div>

      <Dialog open={review !== null} onOpenChange={(isOpen) => (isOpen ? null : closeReview())}>
        <DialogContent
          onOpenAutoFocus={(e) => {
            // an odd price: focus starts on Cancel, so Enter doesn't send it
            if (priceNote) return;
            e.preventDefault();
            confirmRef.current?.focus();
          }}
        >
          <DialogHeader>
            <DialogTitle>Review order</DialogTitle>
            <DialogDescription>{review?.route ? routeDescribe(review.route) : isPrediction ? `${describe} · ${market.name}` : describe}</DialogDescription>
          </DialogHeader>
          {review?.pct !== undefined ? (
            <p className="text-[12px]">
              This order uses <span className="tabular-nums text-warn">{Math.round(review.pct)}%</span> of your available balance{review.route && " on one venue"}.
            </p>
          ) : null}
          {priceNote && (
            <p role="alert" className="text-[12px] text-warn">
              {priceNote}. Check it before you send.
            </p>
          )}
          <dl className="flex flex-col gap-1.5 text-[12px]">
            <div className="flex justify-between">
              <dt className="text-muted-foreground">Type</dt>
              <dd>{typeLabel(type)}</dd>
            </div>
            {!isPrediction && !reduceOnly && route !== "algo" && (
              <div className="flex justify-between">
                <dt className="text-muted-foreground">Leverage</dt>
                <dd className="tabular-nums">{leverageText(reviewTargets, market, lev)}</dd>
              </div>
            )}
            {[...(review?.route ? routeRows(review.route) : quote.rows), ...tpslRows].map(([k, v]) => (
              <div key={k} className="flex justify-between">
                <dt className="text-muted-foreground">{k}</dt>
                <dd className="tabular-nums">{v}</dd>
              </div>
            ))}
          </dl>
          <LeverageWarning lines={changesFor(reviewTargets)} />
          {review?.route && review.route.legs.length > 1 && (
            <p className="text-[11px] text-muted-foreground">
              {review.route.legs.length} separate orders: one can fill while another fails.
              {tpslRows.length > 0 && " TP / SL is set on each venue and closes only that venue's position."}
            </p>
          )}
          <DialogFooter>
            <Button variant="secondary" onClick={closeReview}>
              Cancel
            </Button>
            <Button ref={confirmRef} onClick={() => void (review?.route ? executeRoute(review.route) : execute())} disabled={(review?.route ? routeBlock : reason) !== null}>
              Confirm {review?.route ? `${routeVerb} ${trim(review.route.size, 6)} ${market.symbol}` : quote.label}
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
            size="cta"
            className={isDisabled ? "bg-fill-strong text-muted-foreground disabled:opacity-100" : isLong ? SUBMIT_LONG : SUBMIT_SHORT}
          >
            {flight ? <IconLoader2 className="animate-spin" aria-hidden /> : null}
            {flight ? (flight.phase === "sending" ? "Submitting…" : "Waiting for the venue") : idleText}
            {isDisabled ? null : <kbd className="ml-1 tabular-nums text-[11px] opacity-60">⌘↵</kbd>}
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
        <Button size="cta" disabled={running} onClick={() => go(activatePhoenix)}>
          {running && <IconLoader2 className="animate-spin" aria-hidden />}
          Activate Phoenix
        </Button>
        <p className="text-center text-[11px] text-muted-foreground">{PHOENIX_RENT_NOTE}</p>
      </div>
    );
  }
  if (venue === "hyperliquid") return <HyperliquidKey />;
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
        <Button size="cta" disabled={running} onClick={() => go(approvePacificaKey)}>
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
        <Button size="cta" onClick={() => openFunds("pacifica", "deposit")}>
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
  setReduceOnly: (v: boolean) => void;
  applyPrice: (target: Market, price: number, canPlace: boolean, nonce: number) => void;
  applyStop: (target: Market, price: number) => void;
  placePresetOrder: (presetIndex: number, side: Side | undefined, nonce: number) => void;
  placeAtBest: (side: Side | undefined, nonce: number) => void;
}) {
  const intent = useUi((s) => s.ticketIntent);
  const seen = useRef(intent?.nonce);
  const { id, config, link, market, setIsLong, setReduceOnly, applyPrice, applyStop, placePresetOrder, placeAtBest } = p;

  useEffect(() => {
    if (!intent || intent.nonce === seen.current) return;
    seen.current = intent.nonce;
    // unlinked sender reaches only unlinked tickets; colour groups stay untouched
    if (intent.ticketId ? intent.ticketId !== id : intent.link !== link) return;
    if (intent.presetOrder !== undefined) return placePresetOrder(intent.presetOrder, intent.side, intent.nonce);
    if (intent.isAtBest) return placeAtBest(intent.side, intent.nonce);
    if (intent.market) {
      const boards = useBoards.getState();
      const before = link === "none" ? config.market : boards.linkGroups[link];
      const show = (m: MarketRef) => (link === "none" ? boards.updateWidget(id, { config: { ...config, market: m } }) : boards.setLinkMarket(link, m));
      show(intent.market);
      // a merged book row belongs to one venue, and every linked widget moves there: say so
      if (before?.venue === "merged" && intent.market.venue !== "merged") {
        toast.info(`${link === "none" ? "The ticket" : `Every ${link} widget`} now shows ${intent.market.symbol} on ${VENUE_LABEL[intent.market.venue]}`, {
          action: { label: "Undo", onClick: () => show(before) },
        });
      }
    }
    if (intent.side) setIsLong(intent.side === "long" || intent.side === "yes");
    if (intent.isOpening) setReduceOnly(false);
    if (intent.price === undefined) return;
    const target = intent.market ? findMarket(intent.market) : market;
    if (!target || target.kind === "prediction") return;
    if (intent.isStop) return applyStop(target, intent.price);
    applyPrice(target, intent.price, intent.canPlace ?? false, intent.nonce);
  }, [intent, id, config, link, market, setIsLong, setReduceOnly, applyPrice, applyStop, placePresetOrder, placeAtBest]);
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
            <span className="relative tabular-nums text-[11px] opacity-80">{s.price}</span>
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
  allowsMerged: true,
  supports: () => true,
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" } },
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 10 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Pick the market from the header. B / S switch side, ⌘↵ submits.</p>,
  View: ({ id, config, market }) => {
    // merged: the first venue with live prices sizes the inputs
    const resolved = useMarket((s) => {
      if (market.venue !== "merged") return findMarket(market);
      const listed = resolveMarkets(market);
      return listed.find((m) => !m.isolatedOnly && s.feeds[m.venue].status === "live" && Date.now() - s.feeds[m.venue].updatedAt < STALE_AFTER_MS) ?? listed[0];
    });
    if (!resolved) return <WidgetEmpty message="Pick a market to trade." />;
    if (isVenueSpot(resolved)) return <VenueSpotTicket key={resolved.id} id={id} market={resolved} />;
    if (resolved.kind === "spot") return <SpotTicket key={resolved.id} id={id} market={resolved} />;
    const isMerged = market.venue === "merged" && peersOf(resolved, useMarket.getState().markets).length > 1;
    return <Ticket id={id} config={config} market={resolved} isMerged={isMerged} />;
  },
};

export default orderTicket;
