import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { IconShieldLock, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { source, toErrorDto } from "@/data/source";
import { needsMigration } from "@/lib/walletAuth";
import { WalletPasswordFields, isWrongPassword, useWalletPassword } from "@/overlays/walletSetup/WalletPasswordFields";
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
  // with other wallets here the file already has a password, and this one joins them under it
  const form = useWalletPassword();
  const [error, setError] = useState<string>();
  const [isBusy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (form.blocker || isBusy) return;
    setBusy(true);
    setError(undefined);
    try {
      setWallet(await source.walletMigrate(form.password, form.touchId));
      form.clear();
      toast.success("Wallet secured with your password");
      onDone();
    } catch (err) {
      const { message } = toErrorDto(err);
      if (isWrongPassword(message)) form.markWrong();
      else setError(message);
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <WalletPasswordFields form={form} />
      {error && (
        <p role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="ghost" onClick={onDone}>Later</Button>
        <Button type="submit" disabled={!!form.blocker || isBusy}>{isBusy ? "Moving…" : form.passwordSet ? "Move wallet" : "Set password"}</Button>
      </DialogFooter>
    </form>
  );
}
