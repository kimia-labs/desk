import { useEffect, useState } from "react";
import { toast } from "sonner";
import { WidgetEmpty } from "@/board/WidgetStates";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import { formatNumber, formatUsd } from "@/lib/format";
import type { Market, OrderSide, SpotQuote } from "@/model";
import { noteSubmit, record } from "@/store/journal";
import { AmountField, Segmented } from "../fields";
import { PreTradeCheck } from "../preTrade";

const SLIPPAGE_BPS = 50;
const DEBOUNCE_MS = 300;
/** Well inside the 30 s quote lifetime. */
const REFRESH_MS = 10_000;
const SIDES = [
  { value: "buy", label: "Buy" },
  { value: "sell", label: "Sell" },
];

/** Live Jupiter quote for a USDC buy / token sell; refetches when `nonce` changes (quotes are single use). */
function useSpotQuote(mint: string, side: OrderSide, amount: number, nonce: number) {
  const [state, setState] = useState<{ quote?: SpotQuote; error?: string }>({});
  useEffect(() => {
    setState({});
    if (!(amount > 0)) return;
    let isCurrent = true;
    const size = side === "buy" ? { unit: "usd" as const, value: String(amount) } : { unit: "base" as const, value: String(amount) };
    const load = () =>
      source.spotQuote({ mint, side, size, slippageBps: SLIPPAGE_BPS }).then(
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
  }, [mint, side, amount, nonce]);
  return state;
}

/** Spot = Jupiter swap: no leverage, TP/SL or reduce-only. */
export function SpotTicket({ id, market }: { id: string; market: Market }) {
  const [side, setSide] = useState<OrderSide>("buy");
  const [amount, setAmount] = useState("");
  const [nonce, setNonce] = useState(0);
  const [isSending, setIsSending] = useState(false);
  const mint = market.address ?? "";
  const { quote, error } = useSpotQuote(mint, side, Number(amount), nonce);
  if (!mint) return <WidgetEmpty message="This market has no token mint." />;
  const isBuy = side === "buy";
  const baseSize = quote ? (isBuy ? quote.outAmount : quote.inAmount) : 0;

  async function swap() {
    if (!quote || isSending) return;
    setIsSending(true);
    noteSubmit(quote.quoteId, { venue: market.venue, market: { venue: market.venue, symbol: market.symbol }, side, preMark: quote.refPx, quote });
    try {
      const result = await source.spotSwap(quote.quoteId);
      record(result);
      toast.success(`Swapped ${formatNumber(result.filledSize, 4)} ${market.symbol} @ ${formatUsd(result.avgPrice ?? quote.refPx, 6)}`);
      setAmount("");
    } catch (e) {
      toast.error(`Swap failed: ${toErrorDto(e).message}`, { duration: Infinity });
    } finally {
      setIsSending(false);
      setNonce((n) => n + 1);
    }
  }

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-3 text-[12px]">
      <Segmented label="Side" value={side} onChange={(v) => setSide(v as OrderSide)} items={SIDES} />
      <AmountField
        id={`${id}-amount`}
        label={isBuy ? "Spend" : "Sell"}
        value={amount}
        placeholder="0"
        onChange={setAmount}
        step={1}
        suffix={<span className="text-muted-foreground">{isBuy ? "USDC" : market.symbol}</span>}
      />
      {quote && (
        <dl className="flex flex-col gap-1">
          {[
            ["Receive", `${formatNumber(quote.outAmount, 4)} ${isBuy ? market.symbol : "USDC"}`],
            ["All-in cost", formatUsd(quote.costUsd)],
            ["Route", quote.routeLabel || "Jupiter"],
            ["Max slippage", `${formatNumber(SLIPPAGE_BPS / 100)}%`],
          ].map(([k, v]) => (
            <div key={k} className="flex items-baseline justify-between">
              <dt className="text-muted-foreground">{k}</dt>
              <dd className="font-mono tabular-nums">{v}</dd>
            </div>
          ))}
        </dl>
      )}
      {error && <p className="text-neg">{error}</p>}
      {quote && <PreTradeCheck market={market} side={side} size={baseSize} price={quote.refPx} quote={quote} />}
      <Button className="mt-auto" disabled={!quote || isSending} onClick={swap}>
        {isSending ? "Swapping…" : `${isBuy ? "Buy" : "Sell"} ${market.symbol}`}
      </Button>
    </div>
  );
}
