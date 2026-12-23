import { useEffect } from "react";
import { IconLock, IconLockOpen } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { useAccount } from "@/store/account";
import { useSession } from "@/store/session";
import { NavTip } from "@/shell/NavTip";

const MINUTE_MS = 60_000;

/** Time left as "12m", or "45s" in the last minute. */
function formatLeft(ms: number) {
  if (ms >= MINUTE_MS) return `${Math.ceil(ms / MINUTE_MS)}m`;
  return `${Math.max(0, Math.ceil(ms / 1000))}s`;
}

/**
 * Trading lock state in the top nav: click to lock, or to unlock with Touch ID. Hidden in
 * every-trade mode and when there's no signing key (no wallet / watch-only): nothing to unlock.
 */
export function SessionChip() {
  const mode = useSession((s) => s.mode);
  const isUnlocked = useSession((s) => s.isUnlocked);
  const hasKey = useAccount((s) => s.wallet.kind === "key");
  if (mode.mode !== "session" || !hasKey) return null;
  return isUnlocked ? <UnlockedChip /> : <LockedChip />;
}

function LockedChip() {
  return (
    <NavTip label="Trading locked: unlock with Touch ID or password">
      <Button
        variant="ghost"
        size="sm"
        aria-label="Unlock trading"
        onClick={() => void useSession.getState().ensureUnlocked()}
        className="h-8 gap-1.5 px-2 text-[13px] text-muted-foreground"
      >
        <IconLock aria-hidden className="h-4 w-4" />
        Locked
      </Button>
    </NavTip>
  );
}

function UnlockedChip() {
  const lockAt = useSession((s) => s.lockAt);
  const now = useNow();
  const left = lockAt === undefined ? undefined : lockAt - now;
  // the session may have locked while idle (mock checks lazily): re-read once the countdown ends
  const hasExpired = left !== undefined && left <= 0;
  useEffect(() => {
    if (hasExpired) void useSession.getState().refresh();
  }, [hasExpired]);

  const label = left === undefined ? "Trading unlocked until you quit. Click to lock" : "Trading unlocked; locks when idle. Click to lock";
  return (
    <NavTip label={label}>
      <Button
        variant="ghost"
        size="sm"
        aria-label="Lock trading"
        onClick={() => void useSession.getState().lock()}
        className={cn("h-8 gap-1.5 px-2 tabular-nums text-[13px] text-pos")}
      >
        <IconLockOpen aria-hidden className="h-4 w-4" />
        {left !== undefined && formatLeft(left)}
      </Button>
    </NavTip>
  );
}
