import { CoinIcon, VenueLogo } from "@/components/market";
import { FeedGate, WalletGate } from "@/board/WidgetStates";
import { formatNumber, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue, type VenueAccount } from "@/model";
import { useDesk } from "@/store/account";
import { marketById } from "@/store/market";
import { useSettings } from "@/store/settings";
import type { WidgetModule } from "@/widgets/types";
import { closestToLiquidation, liqHealth, marginUsagePct, usageHealth, type Health } from "./marginMath";

type Config = Record<string, never>;

const MARGIN_VENUES: Venue[] = ["pacifica", "phoenix", "hyperliquid"];
const MASK = "••••";
const HEALTH_TEXT: Record<Health, string> = { ok: "text-pos", warn: "text-warn", danger: "text-neg" };
const HEALTH_BAR: Record<Health, string> = { ok: "bg-pos", warn: "bg-warn", danger: "bg-neg" };

function useMoney() {
  const hide = useSettings((s) => s.hideBalances);
  return (usd: number | undefined) => (hide ? MASK : usd === undefined ? "—" : formatUsd(usd));
}

function Margin() {
  const desk = useDesk();
  const accounts = desk.venues.filter((v) => MARGIN_VENUES.includes(v.venue));
  return (
    <ul className="flex h-full flex-col gap-2 overflow-auto p-3 text-[12px]">
      {accounts.map((account) => (
        <VenueMargin key={account.venue} account={account} />
      ))}
    </ul>
  );
}

function VenueMargin({ account }: { account: VenueAccount }) {
  const money = useMoney();
  const usage = marginUsagePct(account);
  return (
    <li className="rounded-control bg-panel-2/50 p-3">
      <div className="flex items-center gap-2">
        <VenueLogo venue={account.venue} />
        <span className="font-medium">{VENUE_LABEL[account.venue]}</span>
        <span className="ml-auto tabular-nums font-medium">{money(account.equityUsd)}</span>
      </div>
      <dl className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1">
        <Stat label="Margin used" value={money(account.marginUsedUsd)} />
        <Stat label="Available" value={money(account.availableUsd)} />
      </dl>
      <UsageBar venue={account.venue} pct={usage} />
      <LiquidationRisk account={account} />
    </li>
  );
}

function UsageBar({ venue, pct }: { venue: Venue; pct: number | null }) {
  const health = usageHealth(pct ?? 0);
  return (
    <div className="mt-2 flex flex-col gap-1">
      <div className="flex justify-between">
        <span className="text-muted-foreground">Margin usage</span>
        <span className={cn("tabular-nums", HEALTH_TEXT[health])}>{pct === null ? "—" : `${formatNumber(pct, 1)}%`}</span>
      </div>
      <div
        role="meter"
        aria-label={`${VENUE_LABEL[venue]} margin usage`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(pct ?? 0)}
        className="h-1.5 overflow-hidden rounded-full bg-line"
      >
        <div className={cn("h-full rounded-full", HEALTH_BAR[health])} style={{ width: `${pct ?? 0}%` }} />
      </div>
    </div>
  );
}

function LiquidationRisk({ account }: { account: VenueAccount }) {
  const worst = closestToLiquidation(account.positions);
  if (!worst) {
    const hasPerps = account.positions.some((p) => p.kind === "perp");
    return <p className="mt-2 text-muted-foreground">{hasPerps ? "No liquidation prices reported" : "No open positions"}</p>;
  }
  const { position, distance } = worst;
  const name = marketById(`${position.venue}:${position.symbol}`)?.name ?? position.symbol;
  return (
    <div className="mt-2 flex justify-between">
      <span className="text-muted-foreground">
        Closest to liq: <CoinIcon symbol={position.symbol} size={14} className="mr-1 inline-flex align-middle" /><span className="text-foreground">{name}</span> <span className="capitalize">{position.side}</span>
      </span>
      <span className={cn("tabular-nums", HEALTH_TEXT[liqHealth(distance)])}>{formatNumber(distance * 100, 1)}% away</span>
    </div>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="tabular-nums">{value}</dd>
    </div>
  );
}

const margin: WidgetModule<Config> = {
  type: "margin",
  title: "Margin",
  group: "Your activity",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 4, h: 6 },
  minSize: { w: 3, h: 4 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Margin usage and liquidation distance per perp venue.</p>,
  View: () => (
    <WalletGate action="see margin">
      <FeedGate venues={MARGIN_VENUES} partial>
        <Margin />
      </FeedGate>
    </WalletGate>
  ),
};

export default margin;
