import { useEffect, useState } from "react";
import { CoinIcon } from "@/components/market";
import { TokenIcon } from "@/components/TokenIcon";
import { WidgetEmpty } from "@/board/WidgetStates";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import { formatNumber, formatUsd } from "@/lib/format";
import { SOL_MINT } from "@/lib/risk/exposure";
import { LAMPORTS_PER_SOL, SOL_RESERVE, placeSpotOrder, shareOf, spendableSol, ticketSwap } from "@/lib/spotTrade";
import { usePoll } from "@/lib/usePoll";
import type { SpotMoney } from "@/gen";
import type { Market, OrderSide, SpotQuote } from "@/model";
import { useAccount } from "@/store/account";
import { lock, lockKey, unlock, useFlights } from "@/store/flights";
import { spotTicker } from "@/store/market";
import { useSession } from "@/store/session";
import { DEFAULT_SIZE_PRESETS, useSettings } from "@/store/settings";
import { useExtraLamports, useSwapProtection } from "@/store/swapProtection";
import { SAFETY_POLL_MS } from "@/widgets/token-safety/SafetyBadge";
import { buyBlock } from "@/widgets/token-safety/safety";
import { AmountField, Segmented } from "../fields";
import { PreTradeCheck } from "../preTrade";
import { SpotOrders, KIND_LABEL } from "./SpotOrders";
import { SwapSettings, usePriorityText } from "./SwapSettings";
import { kindOf, orderLimits, typesFor, type SpotOrderType } from "./orderForm";

const DEBOUNCE_MS = 300;
/** Well inside the 30 s quote lifetime. */
const REFRESH_MS = 10_000;
const BALANCE_POLL_MS = 30_000;
const SELL_PCTS = [25, 50, 100];
const SOL_PRESETS = [0.1, 0.5, 1];
const MONEY = [
  { value: "usdc", label: "USDC" },
  { value: "sol", label: "SOL" },
];
const SIDES = [
  { value: "buy", label: "Buy" },
  { value: "sell", label: "Sell" },
];

/** Live Jupiter quote for a buy with USDC or SOL / token sell; refetches when `nonce` changes (quotes are single use). */
function useSpotQuote(mint: string, side: OrderSide, amount: string, slippageBps: number, money: SpotMoney, nonce: number) {
  const [state, setState] = useState<{ quote?: SpotQuote; error?: string }>({});
  useEffect(() => {
    setState({});
    if (!(Number(amount) > 0)) return;
    let isCurrent = true;
    const value = amount.replace(/\.$/, "");
    const size = { unit: side === "buy" ? ("usd" as const) : ("base" as const), value };
    const load = () =>
      source.spotQuote({ mint, side, size, slippageBps, money, spend: side === "buy" ? value : undefined }).then(
        (quote) => isCurrent && setState({ quote }),
        (e: unknown) => isCurrent && setState({ error: toErrorDto(e).message }),
      );
    const debounce = setTimeout(load, DEBOUNCE_MS);
    const refresh = setInterval(load, REFRESH_MS);
    return () => {
      isCurrent = false;
      clearTimeout(debounce);
      clearInterval(refresh);
    };
  }, [mint, side, amount, slippageBps, money, nonce]);
  return state;
}

/** Spot = Jupiter swap: no leverage, TP/SL or reduce-only. */
export function SpotTicket({ id, market }: { id: string; market: Market }) {
  const [side, setSide] = useState<OrderSide>("buy");
  const [amount, setAmount] = useState("");
  const [nonce, setNonce] = useState(0);
  const [type, setType] = useState<SpotOrderType>("market");
  const [price, setPrice] = useState("");
  const mint = market.address ?? "";
  const slippageBps = useSettings((s) => s.spotSlippageBps);
  const sizePresets = useSettings((s) => s.sizePresets);
  const priority = usePriorityText();
  const isProtected = useSwapProtection((s) => s.tip != null);
  const extra = useExtraLamports();
  const pickedMoney = useSettings((s) => s.spotMoney);
  // SOL itself only trades against USDC
  const money = mint === SOL_MINT ? "usdc" : pickedMoney;
  const coin = money === "sol" ? "SOL" : "USDC";
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const key = lockKey(id, pubkey);
  const isSending = useFlights((s) => key in s.locks);
  const wallet = useAccount((s) => s.walletBalances);
  const { data: held } = usePoll(() => source.spotBalance(mint), BALANCE_POLL_MS, [mint, pubkey, nonce]);
  const { data: safety } = usePoll(() => source.tokenSafety(mint), SAFETY_POLL_MS, [mint]);
  const mode = useSession((s) => s.mode);
  const { quote, error } = useSpotQuote(mint, side, amount, slippageBps, money, nonce);
  if (!mint) return <WidgetEmpty message="This market has no token mint." />;
  const ticker = spotTicker(market);
  const isBuy = side === "buy";
  const baseSize = quote ? (isBuy ? quote.outAmount : quote.inAmount) : 0;
  const spendable = wallet && (money === "sol" ? spendableSol(wallet.sol, extra) : wallet.usdc);
  const balance = isBuy ? (spendable ?? undefined) : held && Number(held.amount);
  const usdPresets = sizePresets.unit === "usd" ? sizePresets.values : DEFAULT_SIZE_PRESETS.values;
  const chips = isBuy
    ? money === "sol"
      ? [
          ...SOL_PRESETS.map((sol) => ({ label: `${sol} SOL`, onClick: () => setAmount(String(sol)) })),
          { label: "Max", onClick: () => spendable && setAmount((Math.floor(spendable * LAMPORTS_PER_SOL) / LAMPORTS_PER_SOL).toFixed(9)) },
        ]
      : usdPresets.map((usd) => ({ label: `$${usd}`, onClick: () => setAmount(String(usd)) }))
    : SELL_PCTS.map((pct) => ({ label: `${pct}%`, onClick: () => held && setAmount(shareOf(held.amount, held.decimals, pct)) }));
  const danger = isBuy && safety ? buyBlock(safety) : undefined;

  const isMarket = type === "market";
  const limits = isMarket ? null : orderLimits(mode);

  function pickSide(next: OrderSide) {
    setType("market");
    setPrice("");
    setSide(next);
    setAmount(""); // money on one side, tokens on the other
  }

  async function swap() {
    if (!quote || !lock(key)) return;
    if (await ticketSwap({ mint, ticker }, side, quote)) setAmount("");
    unlock(key);
    setNonce((n) => n + 1);
  }

  async function place() {
    if (!lock(key)) return;
    const { spotFee } = useSettings.getState();
    const order = { mint, ticker, kind: kindOf(side, type), price: Number(price), amount: amount.replace(/\.$/, ""), money, slippageBps, fee: spotFee };
    if (await placeSpotOrder(order)) setAmount("");
    unlock(key);
  }

  return (
    <div className="flex h-full scroll-pb-16 flex-col gap-3 overflow-y-auto p-3 pb-0 text-[12px]">
      <Segmented label="Side" value={side} onChange={(v) => pickSide(v as OrderSide)} items={SIDES} />
      {mint !== SOL_MINT && (
        <Segmented
          label={isBuy ? "Pay with" : "Get"}
          value={money}
          onChange={(v) => {
            useSettings.getState().set({ spotMoney: v as SpotMoney });
            if (isBuy) setAmount("");
          }}
          items={MONEY.map((m) => ({ ...m, label: `${isBuy ? "Pay with" : "Get"} ${m.label}` }))}
        />
      )}
      <Segmented label="Order type" value={type} onChange={(v) => setType(v as SpotOrderType)} items={typesFor(side)} />
      {!isMarket && (
        <AmountField
          id={`${id}-price`}
          label={`${KIND_LABEL[kindOf(side, type)]}, USD`}
          aside={quote && `Now ${formatUsd(quote.refPx, 8)}`}
          value={price}
          placeholder="0"
          onChange={setPrice}
          step={quote ? quote.refPx / 100 : 1}
          suffix={<span className="text-muted-foreground">USD</span>}
        />
      )}
      <AmountField
        id={`${id}-amount`}
        label={isBuy ? "Spend" : "Sell"}
        aside={balance === undefined ? undefined : `${isBuy && money === "sol" ? "Free" : "Balance"} ${formatNumber(balance, isBuy && money === "usdc" ? 2 : 4)} ${isBuy ? coin : ticker}`}
        value={amount}
        placeholder="0"
        onChange={setAmount}
        step={isBuy && money === "sol" ? 0.1 : 1}
        decimals={isBuy ? (money === "sol" ? 9 : 6) : undefined}
        chips={chips}
        suffix={
          <span className="flex items-center gap-1 text-muted-foreground">
            {isBuy ? <CoinIcon symbol={coin} size={16} /> : <TokenIcon mint={mint} symbol={ticker} className="" />}
            {isBuy ? coin : ticker}
          </span>
        }
      />
      {balance !== undefined && Number(amount) > balance && <p className="text-warn">More than the wallet {isBuy && money === "sol" ? "can spend" : "holds"}.</p>}
      {isBuy && money === "sol" && <p className="text-muted-foreground">Desk keeps {SOL_RESERVE} SOL back for fees and account rent.</p>}
      {danger && <p className="text-neg">Careful: {danger}.</p>}
      <SwapSettings id={id} />
      {!isMarket && (
        <p className="text-muted-foreground">
          Desk watches the price and swaps for you. This works only while Desk is open and unlocked, not while it is closed. The price must hold for two checks and match a live quote, so a short spike can pass. The fill can be up to {formatNumber(slippageBps / 100)}% worse than that quote.
        </p>
      )}
      {limits && <p className="text-warn">{limits.text}</p>}
      {isMarket && quote && (
        <dl className="flex flex-col gap-1">
          {[
            ["Receive", `${formatNumber(quote.outAmount, 4)} ${isBuy ? ticker : coin}${!isBuy && money === "sol" ? ` (${formatUsd(quote.outUsd)})` : ""}`],
            ["Route", quote.routeLabel || "Jupiter"],
            ["Max slippage", `${formatNumber(slippageBps / 100)}%`],
            [isProtected ? "Protection tip" : "Priority fee", priority],
          ].map(([k, v]) => (
            <div key={k} className="flex items-baseline justify-between">
              <dt className="text-muted-foreground">{k}</dt>
              <dd className="tabular-nums">{v}</dd>
            </div>
          ))}
        </dl>
      )}
      {error && <p className="text-neg">{error}</p>}
      {isMarket && quote && <PreTradeCheck market={market} side={side} size={baseSize} price={quote.refPx} quote={quote} />}
      <SpotOrders mint={mint} />
      <div className="sticky bottom-0 z-10 -mx-3 mt-auto border-t border-line bg-panel p-3">
        {isMarket ? (
          <Button size="cta" disabled={!quote || isSending} onClick={swap}>
            {isSending ? "Swapping…" : `${isBuy ? "Buy" : "Sell"} ${ticker}`}
          </Button>
        ) : (
          <Button size="cta" disabled={!(Number(price) > 0 && Number(amount) > 0) || isSending || limits?.isBlocked} onClick={place}>
            {isSending ? "Placing…" : "Place order"}
          </Button>
        )}
      </div>
    </div>
  );
}
