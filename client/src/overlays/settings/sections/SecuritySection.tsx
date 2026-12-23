import { useId, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { IconFingerprint, IconLock, IconShieldLock } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { PasswordInput } from "@/components/PasswordInput";
import { Switch } from "@/components/ui/switch";
import { NewPasswordFields } from "@/components/wallet/NewPasswordFields";
import { source, toErrorDto } from "@/data/source";
import { newPasswordError } from "@/lib/passwordStrength";
import { confirmWithPassword } from "@/lib/sensitive";
import { authErrorText } from "@/lib/walletAuth";
import { canTrade, setWallet, useAccount } from "@/store/account";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { MigrateWalletDialog } from "@/shell/MigrationBanner";

/** Wallet password + Touch ID. Only for a wallet that can sign (watch-only has nothing to protect). */
export function SecuritySection() {
  const wallet = useAccount((s) => s.wallet);
  if (!canTrade(wallet)) {
    return <SettingRow icon={IconShieldLock} title="Wallet password" description="Add a wallet that can sign to set a password and Touch ID." />;
  }
  if (wallet.storage === "keychain") return <MigrateRow />;
  return (
    <>
      <ChangePasswordRow />
      <TouchIdRow isOn={wallet.touchId} />
    </>
  );
}

function MigrateRow() {
  const [isOpen, setOpen] = useState(false);
  return (
    <SettingRow icon={IconShieldLock} title="Wallet password" description="Your key is still in the Keychain. Set a password to move it into the encrypted file.">
      <Button size="sm" onClick={() => setOpen(true)}>Set password</Button>
      <MigrateWalletDialog open={isOpen} onOpenChange={setOpen} />
    </SettingRow>
  );
}

function TouchIdRow({ isOn }: { isOn: boolean }) {
  const toggle = async (enabled: boolean) => {
    const done = await confirmWithPassword(enabled ? "Enter your password to turn on Touch ID" : "Enter your password to turn off Touch ID", (password) =>
      source.walletSetTouchId(enabled, password),
    );
    if (!done) return;
    setWallet(done.value);
    toast.success(enabled ? "Touch ID on" : "Touch ID off");
  };
  return (
    <SettingRow icon={IconFingerprint} title="Touch ID" description="Unlock and confirm with your fingerprint. The password always works too.">
      <Switch checked={isOn} onCheckedChange={(v) => void toggle(v)} aria-label="Touch ID" />
    </SettingRow>
  );
}

function ChangePasswordRow() {
  const [isOpen, setOpen] = useState(false);
  return (
    <SettingRow icon={IconLock} title="Change password" description="Needs your current password">
      <Button variant="secondary" size="sm" onClick={() => setOpen(true)}>Change</Button>
      <Dialog open={isOpen} onOpenChange={setOpen}>
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>Change wallet password</DialogTitle>
            <DialogDescription>If you forget it and Touch ID is off, you'll need your recovery phrase.</DialogDescription>
          </DialogHeader>
          {isOpen && <ChangePasswordForm onDone={() => setOpen(false)} />}
        </DialogContent>
      </Dialog>
    </SettingRow>
  );
}

function ChangePasswordForm({ onDone }: { onDone: () => void }) {
  const currentId = useId();
  const [current, setCurrent] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string>();
  const [isBusy, setBusy] = useState(false);
  const blocker = newPasswordError(password, confirm);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!current || blocker || isBusy) return;
    setBusy(true);
    setError(undefined);
    try {
      await source.walletChangePassword(current, password);
      toast.success("Password changed");
      onDone();
    } catch (err) {
      setError(authErrorText(toErrorDto(err).message));
      setCurrent("");
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <div className="flex flex-col gap-2">
        <label htmlFor={currentId} className="text-[12px] text-muted-foreground">
          Current password
        </label>
        <PasswordInput id={currentId} autoComplete="current-password" autoFocus value={current} onChange={(e) => setCurrent(e.target.value)} />
      </div>
      <NewPasswordFields password={password} confirm={confirm} onPassword={setPassword} onConfirm={setConfirm} error={blocker} />
      {error && (
        <p role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="ghost" onClick={onDone}>Cancel</Button>
        <Button type="submit" disabled={!current || !!blocker || isBusy}>{isBusy ? "Saving…" : "Change password"}</Button>
      </DialogFooter>
    </form>
  );
}
