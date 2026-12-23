import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { source, toErrorDto } from "@/data/source";
import { setWallet } from "@/store/account";

const PUBKEY_RE = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

type Props = { name?: string; onDone?: () => void; onError: (message: string | null) => void };

export function WatchWallet({ name, onDone, onError }: Props) {
  const [watchKey, setWatchKey] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const pubkey = watchKey.trim();
    if (!PUBKEY_RE.test(pubkey)) return onError("That isn't a valid Solana public key.");
    try {
      setWallet(await source.walletWatch(pubkey, name));
      toast.success("Watching wallet");
      onDone?.();
    } catch (err) {
      onError(toErrorDto(err).message);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <Label htmlFor="wallet-watch">Public key</Label>
      <Input
        id="wallet-watch"
        value={watchKey}
        onChange={(e) => setWatchKey(e.target.value)}
        placeholder="7xKX…9fPq"
        autoComplete="off"
        spellCheck={false}
        className="font-mono text-[12px]"
      />
      <p className="text-[11px] text-muted-foreground">Watch-only shows balances and positions. It can't sign trades.</p>
      <Button type="submit">Watch</Button>
    </form>
  );
}
