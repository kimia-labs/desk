import { VenueLogo } from "@/components/market";
import { FeedGate, WalletGate } from "@/board/WidgetStates";
import { formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue, type VenueAccount, type VenueStatus } from "@/model";
import { useDesk } from "@/store/account";
import type { WidgetModule } from "@/widgets/types";

type Config = Record<string, never>;

const ALL_VENUES: Venue[] = ["pacifica", "phoenix", "jupiter_predict"];

const STATUS_DOT: Record<VenueStatus, string> = {
  ok: "bg-pos",
  stale: "bg-warn",
  disconnected: "bg-neutral-500",
  needs_key: "bg-up",
};

const STATUS_LABEL: Record<VenueStatus, string> = {
  ok: "Connected",
  stale: "Stale",
  disconnected: "Disconnected",
  needs_key: "Needs key",
};

function Pnl({ value, className }: { value: number; className?: string }) {
  return <span className={cn("font-mono", value >= 0 ? "text-pos" : "text-neg", className)}>{formatSignedUsd(value)}</span>;
}

function Balances() {
  const desk = useDesk();
  return (
    <div className="flex h-full flex-col overflow-auto p-3 text-[12px]">
      <div className="px-1 pb-3">
        <p className="text-muted-foreground">Desk balance</p>
        <p className="font-mono text-[22px] font-semibold tabular-nums">{formatUsd(desk.totalEquityUsd)}</p>
        <p className="text-muted-foreground">
          uPnL <Pnl value={desk.uPnl} />
        </p>
      </div>
      <ul className="flex flex-col gap-2">
        {desk.venues.map((v) => (
          <VenueRow key={v.venue} account={v} />
        ))}
      </ul>
    </div>
  );
}

function VenueRow({ account: v }: { account: VenueAccount }) {
  const marginUsed = v.marginUsedUsd ?? 0;
  const usedPct = v.equityUsd > 0 ? Math.min(100, (marginUsed / v.equityUsd) * 100) : 0;
  return (
    <li className="rounded-control bg-panel-2/50 p-3">
      <div className="flex items-center gap-2">
        <VenueLogo venue={v.venue} />
        <span className="font-medium">{VENUE_LABEL[v.venue]}</span>
        <span
          role="img"
          aria-label={STATUS_LABEL[v.status]}
          title={STATUS_LABEL[v.status]}
          className={cn("h-2 w-2 rounded-full", STATUS_DOT[v.status])}
        />
        <span className="ml-auto font-mono font-medium tabular-nums">{formatUsd(v.equityUsd)}</span>
      </div>
      <dl className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1">
        <Stat label="Collateral" value={formatUsd(v.collateralUsd ?? 0)} />
        <Stat label="Available" value={formatUsd(v.availableUsd ?? 0)} />
        <Stat label="Margin used" value={formatUsd(marginUsed)} />
        <div className="flex justify-between">
          <dt className="text-muted-foreground">uPnL</dt>
          <dd>
            <Pnl value={v.uPnl} />
          </dd>
        </div>
      </dl>
      <div
        role="meter"
        aria-label={`${VENUE_LABEL[v.venue]} margin used`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(usedPct)}
        className="mt-2 h-1 overflow-hidden rounded-full bg-line"
      >
        <div className="h-full rounded-full bg-up" style={{ width: `${usedPct}%` }} />
      </div>
    </li>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="font-mono tabular-nums">{value}</dd>
    </div>
  );
}

const balances: WidgetModule<Config> = {
  type: "balances",
  title: "Balances",
  group: "Account",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 4, h: 6 },
  minSize: { w: 3, h: 4 },
  Settings: () => <p className="text-[12px] text-muted-foreground">No options.</p>,
  View: () => (
    <WalletGate action="see balances">
      <FeedGate venues={ALL_VENUES}>
        <Balances />
      </FeedGate>
    </WalletGate>
  ),
};

export default balances;
