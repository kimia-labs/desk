import type { ReactNode } from "react";
import { IconAlertTriangle, IconWallet } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { STATUS_DOT } from "@/components/market";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { retryVenue } from "@/data/connect";
import { hasWallet, useAccount } from "@/store/account";
import { STALE_AFTER_MS, useMarket } from "@/store/market";
import { useUi } from "@/store/ui";

// Shared states every widget renders (UI.md §3): loading · empty · stale · error · needs-wallet.

export function WidgetLoading({ rows = 6 }: { rows?: number }) {
  return (
    <div role="status" aria-busy="true" aria-label="Loading" className="flex h-full flex-col gap-2 p-4">
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} className="h-4 rounded-md bg-panel-2" style={{ width: `${90 - ((i * 13) % 40)}%` }} />
      ))}
    </div>
  );
}

export function WidgetEmpty({ message, action }: { message: string; action?: { label: string; onClick: () => void } }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 p-4 text-center">
      <p className="text-[12px] text-muted-foreground">{message}</p>
      {action && (
        <Button size="sm" variant="secondary" onClick={action.onClick}>
          {action.label}
        </Button>
      )}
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
 * Shows loading / error until every venue feed the widget needs is live.
 * `partial`: multi-venue widgets render as soon as one venue is live, flagging broken venues per row.
 */
export function FeedGate({ venues, partial, children }: { venues: Venue[]; partial?: boolean; children: ReactNode }) {
  const feeds = useMarket((s) => s.feeds);
  if (partial) {
    if (!venues.some((v) => feeds[v].status === "live") && venues.some((v) => feeds[v].status === "loading")) return <WidgetLoading />;
    const down = venues.filter((v) => feeds[v].status === "error");
    return (
      <div className="flex h-full flex-col">
        {down.map((v) => (
          <div key={v} role="alert" className="flex items-center gap-2 border-b border-line px-3 py-1.5 text-[12px] text-muted-foreground">
            <span className={cn("h-2 w-2 rounded-full", STATUS_DOT.disconnected)} aria-hidden />
            <span className="min-w-0 flex-1">{VENUE_LABEL[v]} feed disconnected.</span>
            <Button size="xs" variant="secondary" onClick={() => retryVenue(v)}>
              Retry
            </Button>
          </div>
        ))}
        <div className="min-h-0 flex-1">{children}</div>
      </div>
    );
  }
  const broken = venues.find((v) => feeds[v].status === "error");
  if (broken) {
    return <WidgetError message={`${VENUE_LABEL[broken]} feed disconnected.`} onRetry={() => retryVenue(broken)} />;
  }
  if (venues.some((v) => feeds[v].status === "loading")) return <WidgetLoading />;
  return children;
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
