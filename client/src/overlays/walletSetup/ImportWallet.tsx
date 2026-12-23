import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import { setWallet } from "@/store/account";
import { secretShapeError } from "@/overlays/walletSetup/recoveryPhrase";
import { SecretTextarea } from "@/overlays/walletSetup/SecretTextarea";
import { WalletPasswordFields, isWrongPassword, useWalletPassword } from "@/overlays/walletSetup/WalletPasswordFields";

type Props = { name?: string; onDone?: () => void; onError: (message: string | null) => void };

export function ImportWallet({ name, onDone, onError }: Props) {
  const [secret, setSecret] = useState("");
  const [isBusy, setIsBusy] = useState(false);
  const form = useWalletPassword();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (form.blocker || isBusy) return;
    const shapeError = secretShapeError(secret);
    if (shapeError) return onError(shapeError);
    setIsBusy(true);
    onError(null);
    const value = secret.trim();
    setSecret("");
    try {
      setWallet(await source.walletImport(value, form.password, form.touchId, name));
      form.clear();
      toast.success("Wallet imported");
      onDone?.();
    } catch (err) {
      const { message } = toErrorDto(err);
      if (isWrongPassword(message)) form.markWrong();
      else onError(message);
    } finally {
      setIsBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <SecretTextarea label="Recovery phrase or private key" value={secret} onChange={setSecret} />
      <WalletPasswordFields form={form} />
      <Button type="submit" disabled={!secret.trim() || Boolean(form.blocker) || isBusy}>
        Import
      </Button>
    </form>
  );
}
