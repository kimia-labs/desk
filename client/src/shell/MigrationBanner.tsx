import { useId, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { IconShieldLock, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import { NewPasswordFields } from "@/components/wallet/NewPasswordFields";
import { source, toErrorDto } from "@/data/source";
import { newPasswordError } from "@/lib/passwordStrength";
import { needsMigration } from "@/lib/walletAuth";
import { setWallet, useAccount } from "@/store/account";

/** Keychain wallets keep working; this offers the move into the encrypted file (user: optional). */
export function MigrationBanner() {
  const isNeeded = useAccount((s) => needsMigration(s.wallet));
  const [isDismissed, setDismissed] = useState(false);
  const [isOpen, setOpen] = useState(false);
  if (!isNeeded || isDismissed) return null;
  return (
    <div role="region" aria-label="Wallet security" className="mx-2 mb-2 flex items-center gap-3 rounded-window bg-panel-2/60 px-3 py-2 text-[12px]">
      <IconShieldLock aria-hidden className="h-4 w-4 shrink-0 text-up" />
      <span className="flex-1">Set a password to finish securing your wallet</span>
      <Button size="xs" onClick={() => setOpen(true)}>Set password</Button>
      <Button variant="ghost" size="icon-xs" aria-label="Dismiss until next launch" onClick={() => setDismissed(true)}>
        <IconX aria-hidden />
      </Button>
      <MigrateWalletDialog open={isOpen} onOpenChange={setOpen} />
    </div>
  );
}

/** Moves a Keychain wallet into the encrypted file under a new password. */
export function MigrateWalletDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>Secure your wallet</DialogTitle>
          <DialogDescription>
            Your key moves from the Keychain into an encrypted file that opens with this password. You'll confirm once with Touch ID.
          </DialogDescription>
        </DialogHeader>
        {open && <MigrateForm onDone={() => onOpenChange(false)} />}
      </DialogContent>
    </Dialog>
  );
}

function MigrateForm({ onDone }: { onDone: () => void }) {
  const touchIdId = useId();
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [touchId, setTouchId] = useState(true);
  const [error, setError] = useState<string>();
  const [isBusy, setBusy] = useState(false);
  const blocker = newPasswordError(password, confirm);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (blocker || isBusy) return;
    setBusy(true);
    setError(undefined);
    try {
      setWallet(await source.walletMigrate(password, touchId));
      toast.success("Wallet secured with your password");
      onDone();
    } catch (err) {
      setError(toErrorDto(err).message);
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <NewPasswordFields password={password} confirm={confirm} onPassword={setPassword} onConfirm={setConfirm} error={blocker} autoFocus />
      <div className="flex items-center justify-between gap-3">
        <label htmlFor={touchIdId} className="text-[12px]">
          Also unlock with Touch ID
        </label>
        <Switch id={touchIdId} checked={touchId} onCheckedChange={setTouchId} />
      </div>
      {error && (
        <p role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="ghost" onClick={onDone}>Later</Button>
        <Button type="submit" disabled={!!blocker || isBusy}>{isBusy ? "Moving…" : "Set password"}</Button>
      </DialogFooter>
    </form>
  );
}
