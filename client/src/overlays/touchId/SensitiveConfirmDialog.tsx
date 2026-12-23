import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { useSensitive } from "@/lib/sensitive";
import { usesTouchId } from "@/lib/walletAuth";
import { useAccount } from "@/store/account";
import { AuthPrompt } from "./AuthPrompt";

/** Fresh proof (Touch ID or password) before one sensitive action: deposit, withdraw, export, delete, venue setup. */
export function SensitiveConfirmDialog() {
  const request = useSensitive((s) => s.request);
  const canUseTouchId = useAccount((s) => usesTouchId(s.wallet));
  return (
    <Dialog open={!!request} onOpenChange={(open) => !open && request?.finish(false)}>
      <DialogContent showCloseButton={false} className="flex w-80 flex-col items-center gap-4 pt-7 text-center">
        <DialogTitle className="text-[15px]">Confirm it's you</DialogTitle>
        <DialogDescription className="text-[12px] wrap-anywhere">{request?.reason}</DialogDescription>
        {request && <AuthPrompt key={request.id} canUseTouchId={canUseTouchId && !request.passwordOnly} run={request.run} onDone={request.finish} submitLabel="Confirm" />}
      </DialogContent>
    </Dialog>
  );
}
