import { CoinGeckoLogo, OwnAddressNote } from "@/components/CoinGecko";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { cutShort, useFills } from "@/lib/fills";
import { formatSignedUsd } from "@/lib/format";
import { periodPnl } from "@/lib/portfolio";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { Panel } from "@/pages/portfolio/Panel";
import { EQUITY_RANGES, maskAmount, rangeStart, type EquityRange } from "@/pages/portfolio/portfolioMath";
import { useAccount, useDesk } from "@/store/account";
import { spotSince, useWalletEntries } from "@/store/journal";
import { useSettings } from "@/store/settings";

const POLL_MS = 300_000;

const HOUR_MS = 3_600_000;

/** Funding since the period's start, and the equity log around it (what open PnL was then). */
async function loadPeriod(range: EquityRange) {
  const since = rangeStart(range, Date.now());
  const [flows, history] = await Promise.all([source.venueFlows(since), since === 0 ? [] : source.equityHistory(since - HOUR_MS, since + HOUR_MS)]);
  return { since, flows, history };
}

const names = (venues: Venue[]) => venues.map((v) => VENUE_LABEL[v]).join(", ");

/** What the period made; what can't be tied to it is on its own lines, outside the total. */
export function WalletsSection() {
  const [range, setRange] = useState<EquityRange>("7d");
  const desk = useDesk();
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const entries = useWalletEntries();
  const { fills, failed } = useFills();
  const period = usePoll(() => loadPeriod(range), POLL_MS, [pubkey, range]);
  const lp = usePoll(() => source.lpPositions(), POLL_MS, [pubkey]);
  const wallet = usePoll(() => (pubkey ? source.walletPnl(pubkey) : Promise.resolve(undefined)), POLL_MS, [pubkey]);

  const since = period.data?.since ?? rangeStart(range, Date.now());
  const spot = spotSince(entries, since);
  const pnl = fills && period.data && periodPnl({ desk, fills, spot: spot.usd, ...period.data });
  const noFunding = period.data?.flows.filter((f) => f.funding === null && f.venue !== "jupiter_predict").map((f) => f.venue) ?? [];
  const short = cutShort(fills ?? [], since);
  const notes = [
    period.error && `Funding and open PnL history unavailable: ${period.error.message}`,
    failed.length > 0 && `Trades not up to date: ${names(failed.map((f) => f.venue))}`,
    short.length > 0 && `Only the latest trades are counted: ${names(short)}`,
    noFunding.length > 0 && `Funding unknown: ${names(noFunding)}`,
    pnl && pnl.openChange === undefined && "Desk wasn't open when this period began, so open PnL is not in the total",
    spot.unknown > 0 && `Spot sales left out, cost unknown: ${spot.unknown}`,
  ].filter(Boolean);

  const aside = EQUITY_RANGES.map((r) => (
    <Button key={r} size="xs" variant={r === range ? "secondary" : "ghost"} aria-pressed={r === range} onClick={() => setRange(r)}>
      {r}
    </Button>
  ));
  return (
    <Panel title="PnL" aside={aside}>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-1 p-4 text-[12px] sm:grid-cols-3 lg:grid-cols-6">
        <Line label={`Total after fees · ${range}`} value={pnl?.total} big />
        <Line label="Closed perps" value={pnl?.realized} />
        <Line label="Funding" value={noFunding.length ? undefined : pnl?.funding} />
        <Line label="Spot sold in Desk" value={pnl?.spot} />
        <Line label="Open perps, change" value={pnl?.openChange} />
        <Line label="Open perps, now" value={pnl?.perpsOpen} />
      </dl>
      <p className="border-t border-line px-4 pt-3 text-[11px] text-muted-foreground">Not in the total</p>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-1 px-4 pt-1 pb-3 text-[12px] sm:grid-cols-3 lg:grid-cols-6">
        <Line label="Open predictions, now" value={pnl?.predictionsOpen} />
        <Line label="LP fees to collect" value={lp.error || lp.data?.some((p) => p.feesUsd === undefined) ? undefined : lp.data?.reduce((s, p) => s + p.feesUsd!, 0)} />
        <div className="flex flex-col">
          <dt className="text-muted-foreground">Wallet PnL · all-time <span className="whitespace-nowrap">(<CoinGeckoLogo className="mr-1 align-[-2px]" />CoinGecko)</span></dt>
          {wallet.error ? (
            <dd className="text-muted-foreground">{cgErrorCopy(wallet.error)}</dd>
          ) : (
            <Amount value={wallet.data && wallet.data.realizedUsd + wallet.data.unrealizedUsd} />
          )}
        </div>
      </dl>
      <div className="px-4 pb-4 text-[11px] text-muted-foreground">
        {notes.length > 0 && <p role="status">{notes.join(". ")}.</p>}
        <OwnAddressNote />
      </div>
    </Panel>
  );
}

function Line({ label, value, big }: { label: string; value?: number; big?: boolean }) {
  return (
    <div className="flex flex-col">
      <dt className="text-muted-foreground">{label}</dt>
      <Amount value={value} big={big} />
    </div>
  );
}

function Amount({ value, big }: { value?: number; big?: boolean }) {
  const hidden = useSettings((s) => s.hideBalances);
  if (value === undefined) return <dd className="tabular-nums text-muted-foreground">—</dd>;
  return (
    <dd className={cn("tabular-nums", value >= 0 ? "text-pos" : "text-neg", big && "text-[15px] font-medium")}>
      {maskAmount(formatSignedUsd(value), hidden)}
    </dd>
  );
}
