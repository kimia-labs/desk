import { useReducer } from "react";
import { source } from "@/data/source";
import { usePoll } from "@/lib/usePoll";
import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { MarketRef } from "@/model";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import type { WidgetModule } from "@/widgets/types";
import { SAFETY_POLL_MS, SafetyCounts } from "./SafetyBadge";
import { checks, counts, type Level } from "./safety";

type Config = { market?: MarketRef };

const TONE: Record<Level, string> = { red: "text-neg", warn: "text-warn", ok: "text-foreground", unknown: "text-muted-foreground" };
const TAG: Partial<Record<Level, string>> = { red: "Red", warn: "Warn" };

function View({ market }: { config: Config; market: MarketRef }) {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => source.tokenSafety(market.symbol), SAFETY_POLL_MS, [market.symbol, attempt]);
  if (!data) {
    if (!error) return <WidgetLoading />;
    if (error.code === "not_found") return <WidgetEmpty message={cgErrorCopy(error)} />;
    return <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
  }
  const list = checks(data);
  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <div className="flex items-center gap-2 border-b border-line px-3 py-2">
        <SafetyCounts {...counts(list)} />
        {data.isNsfw && <span className="rounded bg-panel-2 px-1.5 text-[10px] text-muted-foreground">NSFW</span>}
        <span className="ml-auto text-muted-foreground">Holders {data.holders === undefined ? "unknown" : formatNumber(data.holders, 0)}</span>
      </div>
      {list.map((c) => (
        <div key={c.label} className="flex flex-col border-b border-line/50 px-3 py-1.5">
          <div className="flex items-center gap-2">
            <span className="min-w-0 flex-1">{c.label}</span>
            {TAG[c.level] && <span className={cn("text-[10px] font-medium uppercase", TONE[c.level])}>{TAG[c.level]}</span>}
            <span className={cn("font-mono tabular-nums", TONE[c.level])}>{c.value}</span>
          </div>
          <span className="text-[10px] text-muted-foreground">{c.source}</span>
        </div>
      ))}
    </div>
  );
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Follows the linked spot token.</p>;
}

const tokenSafety: WidgetModule<Config> = {
  type: "token-safety",
  title: "Token safety",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
};

export default tokenSafety;
