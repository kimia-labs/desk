import { useEffect, useRef, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import { shortKey } from "@/lib/format";
import type { WalletStatus } from "@/model";
import { setWallet, useAccount } from "@/store/account";
import { RecoveryPhrase } from "@/overlays/walletSetup/RecoveryPhraseScreen";
import { phraseWords } from "@/overlays/walletSetup/recoveryPhrase";
import { WalletPasswordFields, isWrongPassword, useWalletPassword } from "@/overlays/walletSetup/WalletPasswordFields";

type Props = {
  /** set = add another wallet under this name */
  name?: string;
  onDone?: () => void;
  onError: (message: string | null) => void;
  /** true while the new wallet's phrase is on screen but not yet confirmed */
  onPhrasePending?: (pending: boolean) => void;
};

type Created = { status: WalletStatus; words: string[] };

export function CreateWallet({ name, onDone, onError, onPhrasePending }: Props) {
  const saved = useAccount((s) => s.wallet.saved);
  const [created, setCreated] = useState<Created | null>(null);
  const isAdding = name !== undefined;
  useApplyOnUnmount(isAdding ? undefined : created?.status);

  const finish = (status: WalletStatus, message: string) => {
    setCreated(null);
    onPhrasePending?.(false);
    setWallet(status);
    toast.success(message);
    onDone?.();
  };

  const confirmed = async () => {
    // not saved: the wallet only keeps its "not backed up" note
    finish(await source.walletPhraseConfirmed().catch(() => created!.status), "Wallet created");
  };

  if (created) return <RecoveryPhrase words={created.words} onConfirmed={() => void confirmed()} />;
  if (saved && !isAdding) return <ReconnectWallet saved={saved} onDone={finish} onError={onError} />;
  return (
    <NewWalletForm
      name={name}
      onError={onError}
      onCreated={(status, phrase) => {
        if (!phrase) return finish(status, "Wallet reconnected");
        setCreated({ status, words: phraseWords(phrase) });
        // the dialog for another wallet stays open, so the screens behind it follow at once
        if (isAdding) setWallet(status);
        onPhrasePending?.(true);
      }}
    />
  );
}

/**
 * The wallet exists as soon as walletCreate returns. The store only learns about it after the
 * phrase is confirmed (else Settings would swap this screen out mid-phrase), or on close.
 */
function useApplyOnUnmount(pending: WalletStatus | undefined) {
  const ref = useRef(pending);
  useEffect(() => {
    ref.current = pending;
  }, [pending]);
  useEffect(
    () => () => {
      if (ref.current) setWallet(ref.current);
    },
    [],
  );
}

type FormProps = { name?: string; onCreated: (status: WalletStatus, phrase?: string) => void; onError: (message: string | null) => void };

function NewWalletForm({ name, onCreated, onError }: FormProps) {
  const form = useWalletPassword();
  const [isBusy, setIsBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (form.blocker || isBusy) return;
    setIsBusy(true);
    onError(null);
    try {
      const { status, phrase } = await source.walletCreate(form.password, form.touchId, name);
      form.clear();
      onCreated(status, phrase);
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
      <p className="text-[12px] text-muted-foreground">
        A new wallet is generated on this device and saved in an encrypted file. Your password opens it.
      </p>
      <WalletPasswordFields form={form} />
      <Button type="submit" disabled={Boolean(form.blocker) || isBusy}>
        Create wallet
      </Button>
    </form>
  );
}

type ReconnectProps = { saved: string; onDone: (status: WalletStatus, message: string) => void; onError: (message: string | null) => void };

/** walletCreate reconnects a disconnected wallet; its password is not checked here. */
function ReconnectWallet({ saved, onDone, onError }: ReconnectProps) {
  const reconnect = async () => {
    try {
      const { status } = await source.walletCreate("", false);
      onDone(status, "Wallet reconnected");
    } catch (err) {
      onError(toErrorDto(err).message);
    }
  };
  return (
    <>
      <p className="text-[12px] text-muted-foreground">Your wallet is still saved on this device.</p>
      <Button onClick={reconnect}>Reconnect {shortKey(saved)}</Button>
      <p className="text-[11px] text-muted-foreground">You can add another wallet in Settings › Wallet.</p>
    </>
  );
}
