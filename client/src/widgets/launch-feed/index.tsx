import { QuickBuyButton } from "@/components/QuickBuyButton";
import { QuickBuyRow } from "@/overlays/settings/sections/QuickBuyRow";
import { TokenIcon } from "@/components/TokenIcon";
import { useReducer, useState } from "react";
import { Toggle } from "@/components/ui/toggle";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { source } from "@/data/source";
import { useSubs } from "@/data/connect";
import { formatTimeAgo } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { useBoards, useWidgetLink } from "@/store/boards";
import { useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { LAUNCHPADS, feed, unscored, type Filter, type Score } from "./feed";

/** Server caches the backfill; live rows arrive on the `launches` stream. */
const BACKFILL_MS = 60_000;
const SCORES_MS = 30_000;
const LAUNCHES = [{ type: "launches" as const }];

function View({ id, config }: { id: string; config: Filter }) {
  const link = useWidgetLink(id);
  const now = useNow();
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  useSubs(LAUNCHES);
  const live = useMarket((s) => s.launches);
  const { data, error } = usePoll(() => source.launches(), BACKFILL_MS, [attempt]);
  const save = (patch: Partial<Filter>) => useBoards.getState().updateWidget(id, { config: { ...config, ...patch } });
  const [scores, setScores] = useState<Record<string, Score>>({});
  const rows = feed(live, data ?? [], config, scores);
  const want = config.hideNsfw || config.hideLowScore ? unscored(rows, scores) : [];
  usePoll(
    async () => {
      if (!want.length) return;
      const got = await source.launchScores(want);
      if (got.length) setScores((s) => ({ ...s, ...Object.fromEntries(got.map((g) => [g.mint, g])) }));
    },
    SCORES_MS,
    [want.join()],
  );

  const body = () => {
    if (rows.length) return null;
    if (error) return error.code === "not_found" ? <WidgetEmpty message={cgErrorCopy(error)} /> : <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
    if (!data) return <WidgetLoading />;
    return <WidgetEmpty message="No launches yet." />;
  };

  return (
    <div className="flex h-full flex-col text-[12px]">
      <div className="flex shrink-0 flex-wrap items-center gap-1 px-3 pt-2 pb-1">
        <ToggleGroup type="multiple" size="sm" variant="outline" value={config.dexes ?? []} onValueChange={(dexes) => save({ dexes })} aria-label="Launchpads">
          {Object.entries(LAUNCHPADS).map(([dex, label]) => (
            <ToggleGroupItem key={dex} value={dex} className="text-[11px]">
              {label}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
        <Toggle size="sm" variant="outline" pressed={!!config.hideNsfw} onPressedChange={(hideNsfw) => save({ hideNsfw })} className="text-[11px]">
          Hide NSFW
        </Toggle>
        <Toggle size="sm" variant="outline" pressed={!!config.hideLowScore} onPressedChange={(hideLowScore) => save({ hideLowScore })} className="text-[11px]">
          Hide low score
        </Toggle>
      </div>
      {body() ?? (
        <ul className="min-h-0 flex-1 overflow-y-auto">
          {rows.map((r) => (
            <li key={r.mint} className="flex items-center pr-2 hover:bg-panel-2">
              <button
                type="button"
                disabled={link === "none"}
                onClick={() => link !== "none" && useBoards.getState().setLinkMarket(link, { venue: "solana", symbol: r.mint })}
                className="flex min-w-0 flex-1 items-center gap-2 px-3 py-1.5 text-left disabled:cursor-default"
              >
                <span className="min-w-0 flex-1 truncate font-medium"><TokenIcon mint={r.mint} symbol={r.symbol ?? r.mint} />{r.symbol ?? r.mint.slice(0, 6)}</span>
                <span className="rounded bg-panel-2 px-1.5 text-[10px] text-muted-foreground">{LAUNCHPADS[r.dex!]}</span>
                <span className="w-[5ch] text-right tabular-nums text-muted-foreground">{formatTimeAgo(r.at * 1000, now)}</span>
              </button>
              <QuickBuyButton mint={r.mint} ticker={r.symbol ?? r.mint.slice(0, 6)} />
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Settings(_: { config: Filter; onChange: (c: Filter) => void }) {
  return (
    <>
      <p className="text-[12px] text-muted-foreground">Row click opens the token in the linked group.</p>
      <QuickBuyRow isStacked />
    </>
  );
}

const launchFeed: WidgetModule<Filter> = {
  type: "launch-feed",
  title: "Launch feed",
  defaultConfig: {},
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
};

export default launchFeed;
