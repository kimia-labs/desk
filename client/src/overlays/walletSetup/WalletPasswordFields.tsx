import { useId, useState } from "react";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { NewPasswordFields } from "@/components/wallet/NewPasswordFields";
import { isDesktopSource, source } from "@/data/source";
import { newPasswordError } from "@/lib/passwordStrength";
import { useAccount } from "@/store/account";

// ponytail: UA sniff; switch to a `touchIdAvailable` status field once the backend reports it
const TOUCH_ID_POSSIBLE = !isDesktopSource(source) || /Mac/.test(navigator.userAgent);

export const WRONG_PASSWORD_MESSAGE = "Wrong wallet password.";
/** Rust sends "signer: wrong password", the mock "wrong password". */
export const isWrongPassword = (message: string) => message.endsWith("wrong password");

/**
 * Password state for create / import. A first wallet sets a new password (+ Touch ID choice);
 * once the file has one, the user just types it.
 */
export function useWalletPassword() {
  const passwordSet = useAccount((s) => s.wallet.passwordSet);
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [touchId, setTouchId] = useState(TOUCH_ID_POSSIBLE);
  const [isWrong, setIsWrong] = useState(false);
  const blocker = passwordSet ? (password ? undefined : "Enter your wallet password") : newPasswordError(password, confirm);
  const onPassword = (value: string) => {
    setPassword(value);
    setIsWrong(false);
  };
  const clear = () => {
    setPassword("");
    setConfirm("");
  };
  return {
    passwordSet,
    password,
    confirm,
    onPassword,
    onConfirm: setConfirm,
    touchId: TOUCH_ID_POSSIBLE && touchId,
    setTouchId,
    isWrong,
    markWrong: () => setIsWrong(true),
    blocker,
    clear,
  };
}

export type WalletPassword = ReturnType<typeof useWalletPassword>;

export function WalletPasswordFields({ form }: { form: WalletPassword }) {
  if (form.passwordSet) return <ExistingPasswordField form={form} />;
  return (
    <>
      <NewPasswordFields
        password={form.password}
        confirm={form.confirm}
        onPassword={form.onPassword}
        onConfirm={form.onConfirm}
        error={form.blocker}
      />
      {TOUCH_ID_POSSIBLE && <TouchIdToggle checked={form.touchId} onChange={form.setTouchId} />}
    </>
  );
}

function ExistingPasswordField({ form }: { form: WalletPassword }) {
  const id = useId();
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor={id} className="text-[12px] text-muted-foreground">
        Wallet password
      </label>
      <Input
        id={id}
        type="password"
        autoComplete="current-password"
        value={form.password}
        onChange={(e) => form.onPassword(e.target.value)}
        aria-invalid={form.isWrong || undefined}
        aria-describedby={form.isWrong ? `${id}-error` : undefined}
      />
      {form.isWrong && (
        <p id={`${id}-error`} role="alert" className="text-[11px] text-neg">
          {WRONG_PASSWORD_MESSAGE}
        </p>
      )}
    </div>
  );
}

function TouchIdToggle({ checked, onChange }: { checked: boolean; onChange: (on: boolean) => void }) {
  const id = useId();
  return (
    <div className="flex items-center justify-between gap-3">
      <label htmlFor={id} className="text-[12px]">
        Use Touch ID
        <span className="block text-[11px] text-muted-foreground">Unlock with your fingerprint. The password always works too.</span>
      </label>
      <Switch id={id} checked={checked} onCheckedChange={onChange} />
    </div>
  );
}
