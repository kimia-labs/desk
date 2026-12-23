import type { ReactNode } from "react";
import { IconAlertTriangle, IconWallet } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { STATUS_DOT } from "@/components/market";
import { whenText } from "@/lib/oldData";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type ErrorDto, type Venue } from "@/model";
import { retryVenue } from "@/data/connect";
import { hasWallet, useAccount } from "@/store/account";
import { STALE_AFTER_MS, useMarket } from "@/store/market";
import { useUi } from "@/store/ui";

// Shared states every widget renders (UI.md §3): loading · empty · stale · error · needs-wallet.

export function WidgetLoading({ rows = 6 }: { rows?: number }) {
  return (
    <div role="status" aria-busy="true" aria-label="Loading" className="flex h-full flex-col px-3 py-1.5">
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className="flex h-[var(--row-h)] shrink-0 items-center">
          <Skeleton className="h-3 rounded-md bg-panel-2" style={{ width: `${90 - ((i * 13) % 40)}%` }} />
        </div>
      ))}
    </div>
  );
}

export function WidgetEmpty({ message, action }: { message: string; action?: { label: string; onClick: () => void } }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 p-4 text-center">
      <p className="text-[12px] text-muted-foreground">{message}</p>
      {action ? (
        <Button size="sm" variant="secondary" onClick={action.onClick}>
          {action.label}
        </Button>
      ) : null}
    </div>
  );
}

export function WidgetError({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div role="alert" className="flex h-full flex-col items-center justify-center gap-3 p-4 text-center">
      <IconAlertTriangle className="h-5 w-5 text-neg" aria-hidden />
      <p className="text-[12px] text-muted-foreground">{message}</p>
      <Button size="sm" variant="secondary" onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}

/** Widget copy for a failed CoinGecko call (desk-server codes). */
export function cgErrorCopy(e: ErrorDto): string {
  if (e.kind === "rate_limited") return `CoinGecko credit limit reached. New data ${whenText(Date.now() + (e.retryAfterMs ?? 0))}.`;
  switch (e.code) {
    case "coingecko_off":
      return "CoinGecko data needs the Server data source (Settings → Advanced) with a CoinGecko key on the server.";
    case "not_built":
      return "Coming soon.";
    case "not_found":
      return "CoinGecko has no data for this.";
    case "cg_plan":
      return "This needs a higher CoinGecko plan.";
    default:
      return e.message;
  }
}

export function NeedsWallet({ action = "see your account" }: { action?: string }) {
  const openSettings = () => useUi.getState().set({ settingsOpen: true });
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 p-4 text-center">
      <IconWallet className="h-5 w-5 text-muted-foreground" aria-hidden />
      <p className="text-[12px] text-muted-foreground">Connect a wallet to {action}.</p>
      <Button size="sm" onClick={openSettings}>
        Connect wallet
      </Button>
    </div>
  );
}

/**
 * Shows loading until the venue feeds the widget needs are live (`partial`: until one is, for
 * multi-venue widgets). A broken feed never unmounts the widget (a chart would lose its state):
 * it keeps the last data under a Retry notice.
 */
export function FeedGate({ venues, partial, children }: { venues: Venue[]; partial?: boolean; children: ReactNode }) {
  const feeds = useMarket((s) => s.feeds);
  const down = venues.filter((v) => feeds[v].status === "error");
  const anyLoading = venues.some((v) => feeds[v].status === "loading");
  const loading = partial ? anyLoading && !venues.some((v) => feeds[v].status === "live") : anyLoading && !down.length;
  if (loading) return <WidgetLoading />;
  // same wrapper either way, so a feed going down or up never remounts the children
  return (
    <div className="relative h-full min-h-0">
      {children}
      <div className="absolute inset-x-0 bottom-0 flex flex-col">
        {down.map((v) => (
          <div key={v} role="alert" className="flex h-[var(--row-h)] items-center gap-2 border-t border-line bg-panel/95 px-3 text-[12px] text-muted-foreground">
            <span className={cn("h-2 w-2 rounded-full", STATUS_DOT.disconnected)} aria-hidden />
            <span className="min-w-0 flex-1">{VENUE_LABEL[v]} feed disconnected.</span>
            <Button size="xs" variant="secondary" onClick={() => retryVenue(v)}>
              Retry
            </Button>
          </div>
        ))}
      </div>
    </div>
  );
}

/** Account widgets: Connect wallet CTA until a key or watch-only pubkey exists. */
export function WalletGate({ action, children }: { action?: string; children: ReactNode }) {
  const wallet = useAccount((s) => s.wallet);
  return hasWallet(wallet) ? children : <NeedsWallet action={action} />;
}

/** Oldest update among `venues` when any is stale (>10s), else null. */
export function useStaleSince(venues: Venue[], now: number): number | null {
  const feeds = useMarket((s) => s.feeds);
  const stale = venues.filter((v) => feeds[v].status === "live" && now - feeds[v].updatedAt > STALE_AFTER_MS);
  return stale.length ? Math.min(...stale.map((v) => feeds[v].updatedAt)) : null;
}
