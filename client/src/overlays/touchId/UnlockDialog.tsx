import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import type { SecurityMode } from "@/model";
import { useSession } from "@/store/session";
import { FingerprintScan, type ScanState } from "./FingerprintScan";

const STATUS: Record<ScanState, string> = {
  scanning: "Touch the sensor to unlock",
  success: "Unlocked",
  failed: "Not unlocked",
};

function lockRule(mode: SecurityMode) {
  if (mode.mode !== "session" || mode.minutes === null) return "Trades sign without asking until you quit Desk.";
  return `Trades sign without asking until ${mode.minutes} min with no activity.`;
}

/** Session unlock: one Touch ID, animated; the desktop signer shows the system prompt alongside. */
export function UnlockDialog() {
  const scan = useSession((s) => s.scan);
  const mode = useSession((s) => s.mode);
  return (
    <Dialog open={scan !== null} onOpenChange={(open) => !open && useSession.getState().cancelUnlock()}>
      <DialogContent showCloseButton={false} className="flex w-80 flex-col items-center gap-4 pt-7 text-center">
        <FingerprintScan state={scan ?? "success"} />
        <DialogTitle className="text-[15px]">Unlock trading</DialogTitle>
        <DialogDescription className="text-[12px]">{lockRule(mode)}</DialogDescription>
        <p role="status" className="text-[11px] text-muted-foreground">
          {STATUS[scan ?? "success"]}
        </p>
        <Button variant="ghost" size="sm" disabled={scan !== "scanning"} onClick={() => useSession.getState().cancelUnlock()}>
          Cancel
        </Button>
      </DialogContent>
    </Dialog>
  );
}
