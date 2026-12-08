import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { source, toErrorDto } from "@/data/source";
import { shortKey } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import type { WalletStatus } from "@/model";
import { setWallet, useAccount } from "@/store/account";

const PUBKEY_RE = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

/** Create / Import / Watch-only. Used by Settings › Wallet and Onboarding step 1. */
export function WalletSetup({ onDone }: { onDone?: () => void }) {
  const [secret, setSecret] = useState("");
  const [watchKey, setWatchKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const saved = useAccount((s) => s.wallet.saved);

  /** Keys are generated / stored by the source (Rust: Keychain); the UI only keeps the status. */
  const finish = async (run: () => Promise<WalletStatus>, message: string) => {
    try {
      setWallet(await run());
      toast.success(message);
      onDone?.();
    } catch (e) {
      setError(toErrorDto(e).message);
    }
  };

  const create = async () => {
    if (!(await authorize("Create a new wallet in Keychain"))) return;
    await finish(() => source.walletCreate(), "Wallet created");
  };

  /** walletCreate reconnects the saved key rather than making a new one. */
  const reconnect = async () => {
    if (!(await authorize("Reconnect your saved wallet"))) return;
    await finish(() => source.walletCreate(), "Wallet reconnected");
  };

  const importKey = async (e: FormEvent) => {
    e.preventDefault();
    const words = secret.trim().split(/\s+/);
    const isSeed = words.length === 12 || words.length === 24;
    const isBase58 = /^[1-9A-HJ-NP-Za-km-z]{64,88}$/.test(secret.trim());
    if (!isSeed && !isBase58) return setError("Enter a 12 or 24 word seed phrase, or a base58 secret key.");
    if (!(await authorize("Import wallet into Keychain"))) return;
    const value = secret.trim();
    setSecret("");
    await finish(() => source.walletImport(value), "Wallet imported");
  };

  const watch = async (e: FormEvent) => {
    e.preventDefault();
    if (!PUBKEY_RE.test(watchKey.trim())) return setError("That isn't a valid Solana public key.");
    await finish(() => source.walletWatch(watchKey.trim()), "Watching wallet");
  };

  return (
    <Tabs defaultValue="create" onValueChange={() => setError(null)}>
      <TabsList className="w-full">
        <TabsTrigger value="create">{saved ? "Reconnect" : "Create"}</TabsTrigger>
        <TabsTrigger value="import">Import</TabsTrigger>
        <TabsTrigger value="watch">Watch-only</TabsTrigger>
      </TabsList>

      <TabsContent value="create" className="flex flex-col gap-3 pt-2">
        {saved ? (
          <>
            <p className="text-[12px] text-muted-foreground">Your wallet is still saved in the macOS Keychain. Reconnect it with Touch ID.</p>
            <Button onClick={reconnect}>Reconnect {shortKey(saved)}</Button>
            <p className="text-[11px] text-muted-foreground">To create a new wallet, remove the saved one first in Settings › Wallet.</p>
          </>
        ) : (
          <>
            <p className="text-[12px] text-muted-foreground">A new keypair is generated and stored in your macOS Keychain, unlocked by Touch ID.</p>
            <Button onClick={create}>Create wallet</Button>
          </>
        )}
      </TabsContent>

      <TabsContent value="import">
        <form onSubmit={importKey} className="flex flex-col gap-3 pt-2">
          <Label htmlFor="wallet-secret">Seed phrase or base58 secret key</Label>
          <Textarea
            id="wallet-secret"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
            autoComplete="off"
            spellCheck={false}
            className="font-mono text-[12px]"
          />
          <Button type="submit">Import</Button>
        </form>
      </TabsContent>

      <TabsContent value="watch">
        <form onSubmit={watch} className="flex flex-col gap-3 pt-2">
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
      </TabsContent>

      {error && (
        <p role="alert" className="pt-2 text-[12px] text-neg">
          {error}
        </p>
      )}
    </Tabs>
  );
}
