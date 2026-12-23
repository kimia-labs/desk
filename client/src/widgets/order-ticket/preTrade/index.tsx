import { useEffect, useState } from "react";
import { source } from "@/data/source";
import { formatNumber, formatSignedUsd, formatUsd } from "@/lib/format";
import { exposures, portfolioVar } from "@/lib/risk";
import { availableFor } from "@/lib/trading";
import { useAccount } from "@/store/account";
import { useSettings } from "@/store/settings";
import type { Market, OrderSide, SpotQuote } from "@/model";
import { preTradeCheck, type CheckResult } from "./check";

const DEBOUNCE_MS = 400;

const UNAVAILABLE = "unavailable";
// price, usd-sized size and margin move every tick; exact deps would keep the debounce starved on "…"
const coarse = (n?: number) => n?.toPrecision(3);

/** Prediction: cost only. "…" while loading, "unavailable" per failed part. */
export function checkRows(market: Market, result: CheckResult | "loading"): [string, string][] {
  const show = (v: number | undefined, fmt: (n: number) => string) => (result === "loading" ? "…" : v === undefined ? UNAVAILABLE : fmt(v));
  const r = result === "loading" ? {} : result;
  const cost: [string, string] = ["All-in cost", show(r.costUsd, (n) => formatUsd(n))];
  if (market.kind === "prediction") return [cost];
  const unit = market.kind === "spot" ? "" : ` ${market.symbol}`;
  return [["ΔVaR 95", show(r.deltaVar95, (n) => formatSignedUsd(n))], cost, ["Max size", show(r.maxSize, (n) => `${formatNumber(n, 4)}${unit}`)]];
}

/** Advisory only, never blocks submit. `size` in base units; spot passes its live Jupiter `quote`. Leverage defaults to 1x (conservative max size). */
export function PreTradeCheck({ market, side, size, price, quote, leverage }: { market: Market; side: OrderSide; size: number; price: number; quote?: SpotQuote; leverage?: number }) {
  const desk = useAccount((s) => s.desk);
  const availableUsd = availableFor(desk?.venues.find((v) => v.venue === market.venue), market.symbol);
  const maxSlippageBps = useSettings((s) => s.maxSlippageBps);
  const [result, setResult] = useState<CheckResult | "loading">();
  const isActive = size > 0 && price > 0;

  useEffect(() => {
    if (!isActive) return setResult(undefined);
    let isCurrent = true;
    setResult("loading");
    // shortcut: base portfolio is venue positions only, add wallet holdings + LP once Risk (#69) ships them
    const base = desk ? exposures({ desk }) : [];
    const run = setTimeout(() => {
      void preTradeCheck(
        { market, side, size, price, quote, availableUsd, leverage, maxSlippageBps },
        { source, portfolioVar, base },
      ).then((r) => isCurrent && setResult(r));
    }, DEBOUNCE_MS);
    return () => {
      isCurrent = false;
      clearTimeout(run);
    };
    // desk streams often; re-check on trade inputs only
  }, [market.id, side, coarse(size), coarse(price), quote?.quoteId, coarse(availableUsd), leverage, isActive, maxSlippageBps]);

  if (!result) return null;
  const rows = checkRows(market, result);
  return (
    <dl aria-label="Pre-trade check" className="flex flex-col gap-1.5 rounded-control bg-background/40 p-3 text-[12px]">
      {rows.map(([k, v]) => (
        <div key={k} className="flex items-baseline justify-between">
          <dt className="text-muted-foreground">{k}</dt>
          <dd className={v === UNAVAILABLE ? "text-faint" : "tabular-nums"}>{v}</dd>
        </div>
      ))}
    </dl>
  );
}
