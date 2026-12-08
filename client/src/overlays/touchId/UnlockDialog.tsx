import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { source } from "@/data/source";
import { usesTouchId } from "@/lib/walletAuth";
import type { SecurityMode } from "@/model";
import { useAccount } from "@/store/account";
import { useSession } from "@/store/session";
import { AuthPrompt } from "./AuthPrompt";

function lockRule(mode: SecurityMode) {
  if (mode.mode !== "session" || mode.minutes === null) return "Trades sign without asking until you quit Desk.";
  return `Trades sign without asking until ${mode.minutes} min with no activity.`;
}

const finishUnlock = (ok: boolean) => void useSession.getState().finishUnlock(ok);

/** Session unlock: Touch ID first when it's on (the desktop shows the system prompt alongside), else the password. */
export function UnlockDialog() {
  const isOpen = useSession((s) => s.isUnlocking);
  const mode = useSession((s) => s.mode);
  const canUseTouchId = useAccount((s) => usesTouchId(s.wallet));
  return (
    <Dialog open={isOpen} onOpenChange={(open) => !open && finishUnlock(false)}>
      <DialogContent showCloseButton={false} className="flex w-80 flex-col items-center gap-4 pt-7 text-center">
        <DialogTitle className="text-[15px]">Unlock trading</DialogTitle>
        <DialogDescription className="text-[12px]">{lockRule(mode)}</DialogDescription>
        {isOpen && (
          <AuthPrompt canUseTouchId={canUseTouchId} run={(password) => source.unlockSession(password)} onDone={finishUnlock} submitLabel="Unlock" />
        )}
      </DialogContent>
    </Dialog>
  );
}
