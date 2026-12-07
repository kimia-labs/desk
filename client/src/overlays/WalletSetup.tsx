import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { authorize } from "@/lib/touchId";
import { useAccount } from "@/store/account";

const BASE58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const PUBKEY_RE = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

// ponytail: mock keypair; real keys generated + stored in Keychain by Rust signer.rs
function mockPubkey() {
  return Array.from(crypto.getRandomValues(new Uint8Array(44)), (b) => BASE58[b % BASE58.length]).join("");
}

/** Create / Import / Watch-only. Used by Settings › Wallet and Onboarding step 1. */
export function WalletSetup({ onDone }: { onDone?: () => void }) {
  const setWallet = useAccount((s) => s.setWallet);
  const [secret, setSecret] = useState("");
  const [watchKey, setWatchKey] = useState("");
  const [error, setError] = useState<string | null>(null);

  const finish = (pubkey: string, mode: "keypair" | "watch", message: string) => {
    setWallet({ pubkey, mode });
    toast.success(message);
    onDone?.();
  };

  const create = async () => {
    if (!(await authorize("Create a new wallet in Keychain"))) return;
    finish(mockPubkey(), "keypair", "Wallet created");
  };

  const importKey = async (e: FormEvent) => {
    e.preventDefault();
    const words = secret.trim().split(/\s+/);
    const isSeed = words.length === 12 || words.length === 24;
    const isBase58 = /^[1-9A-HJ-NP-Za-km-z]{64,88}$/.test(secret.trim());
    if (!isSeed && !isBase58) return setError("Enter a 12 or 24 word seed phrase, or a base58 secret key.");
    if (!(await authorize("Import wallet into Keychain"))) return;
    setSecret("");
    finish(mockPubkey(), "keypair", "Wallet imported");
  };

  const watch = (e: FormEvent) => {
    e.preventDefault();
    if (!PUBKEY_RE.test(watchKey.trim())) return setError("That isn't a valid Solana public key.");
    finish(watchKey.trim(), "watch", "Watching wallet");
  };

  return (
    <Tabs defaultValue="create" onValueChange={() => setError(null)}>
      <TabsList className="w-full">
        <TabsTrigger value="create">Create</TabsTrigger>
        <TabsTrigger value="import">Import</TabsTrigger>
        <TabsTrigger value="watch">Watch-only</TabsTrigger>
      </TabsList>

      <TabsContent value="create" className="flex flex-col gap-3 pt-2">
        <p className="text-[12px] text-muted-foreground">A new keypair is generated and stored in your macOS Keychain, unlocked by Touch ID.</p>
        <Button onClick={create}>Create wallet</Button>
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
