import { IconHandStop } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { NavTip } from "@/shell/NavTip";
import { useLossLimit } from "@/store/lossLimit";
import { openSettings } from "@/store/ui";

/** Shown only once today's loss limit is reached. */
export function LossChip() {
  const isLocked = useLossLimit((s) => s.status?.locked ?? false);
  if (!isLocked) return null;
  return (
    <NavTip label="Daily loss limit reached: only closing trades until 00:00 UTC">
      <Button variant="ghost" size="sm" onClick={() => openSettings("trading")} className="h-8 gap-1.5 px-2 text-[13px] text-neg">
        <IconHandStop aria-hidden className="h-4 w-4" />
        Loss limit
      </Button>
    </NavTip>
  );
}
