import { QuickBuyButton } from "@/components/QuickBuyButton";
import { QuickBuyRow } from "@/overlays/settings/sections/QuickBuyRow";
import { TokenIcon } from "@/components/TokenIcon";
import { useEffect, useReducer, useRef } from "react";
import { toast } from "sonner";
import { source } from "@/data/source";
import { useSubs } from "@/data/connect";
import { formatCompactUsd, formatNumber, formatTimeAgo } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { useBoards, useWidgetLink } from "@/store/boards";
import { useMarket } from "@/store/market";
import type { GraduationRow } from "@/model";
import type { WidgetModule } from "@/widgets/types";
import { graduated, radar } from "./radar";

type Config = Record<string, never>;

const POLL_MS = 60_000;
const LAUNCHES = [{ type: "launches" as const }];

function View({ id }: { id: string }) {
  const link = useWidgetLink(id);
  const now = useNow();
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  useSubs(LAUNCHES);
  const live = useMarket((s) => s.launches);
  const { data, error } = usePoll(() => source.graduating(), POLL_MS, [attempt]);
  const { near, fresh } = radar(data ?? [], live, Math.floor(now / 1000));
  const wasNear = useRef<ReadonlySet<string>>(new Set());

  useEffect(() => {
    // shortcut: plain toast until #83 lands store/alerts pushAlert("graduation"); switch then.
    for (const r of graduated(wasNear.current, fresh)) toast.success(`${r.pool.baseSymbol} graduated`);
    wasNear.current = new Set(near.map((r) => r.pool.baseMint));
  });

  if (!near.length && !fresh.length) {
    if (error) return error.code === "not_found" ? <WidgetEmpty message={cgErrorCopy(error)} /> : <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
    if (!data) return <WidgetLoading />;
    return <WidgetEmpty message="Nothing near graduation." />;
  }

  const open = (r: GraduationRow) => link !== "none" && useBoards.getState().setLinkMarket(link, { venue: "solana", symbol: r.pool.baseMint });
  const section = (title: string, rows: GraduationRow[], right: (r: GraduationRow) => string) => (
    <>
      <li className="px-3 pt-2 pb-1 text-[11px] text-muted-foreground">{title}</li>
      {rows.map((r) => (
        <li key={r.pool.baseMint} className="flex items-center pr-2 hover:bg-panel-2">
          <button type="button" disabled={link === "none"} onClick={() => open(r)} className="flex min-w-0 flex-1 items-center gap-2 px-3 py-1.5 text-left disabled:cursor-default">
            <span className="min-w-0 flex-1 truncate font-medium"><TokenIcon mint={r.pool.baseMint} symbol={r.pool.baseSymbol} />{r.pool.baseSymbol}</span>
            <span className="rounded bg-panel-2 px-1.5 text-[10px] text-muted-foreground">{r.pool.dex}</span>
            <span className="w-[7ch] text-right tabular-nums text-muted-foreground">{r.pool.fdvUsd === undefined ? "" : formatCompactUsd(r.pool.fdvUsd)}</span>
            <span className="w-[6ch] text-right tabular-nums">{right(r)}</span>
          </button>
          <QuickBuyButton mint={r.pool.baseMint} ticker={r.pool.baseSymbol} />
        </li>
      ))}
    </>
  );

  return (
    <ul className="h-full overflow-y-auto text-[12px]">
      {section("Near (≥ 80%)", near, (r) => `${formatNumber(r.graduationPct, 1)}%`)}
      {section("Fresh graduates (1h)", fresh, (r) => formatTimeAgo(r.completedAt! * 1000, now))}
    </ul>
  );
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return (
    <>
      <p className="text-[12px] text-muted-foreground">Launchpad tokens with FDV ≥ $30k. Row click opens the token in the linked group.</p>
      <QuickBuyRow isStacked />
    </>
  );
}

const graduationRadar: WidgetModule<Config> = {
  type: "graduation-radar",
  title: "Graduation radar",
  defaultConfig: {},
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
};

export default graduationRadar;
