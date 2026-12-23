import { useId, useState } from "react";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useAccount } from "@/store/account";
import { CreateWallet } from "@/overlays/walletSetup/CreateWallet";
import { ImportWallet } from "@/overlays/walletSetup/ImportWallet";
import { WatchWallet } from "@/overlays/walletSetup/WatchWallet";

/** Same limit as Rust (wallets.rs). */
export const WALLET_NAME_MAX = 32;

type Props = {
  /** another wallet beside the ones here: asks for its name */
  isAdding?: boolean;
  onDone?: () => void;
  /** true while a just-created wallet's recovery phrase is not yet confirmed */
  onPhrasePending?: (pending: boolean) => void;
};

/** Create / Import / Watch-only. Used by Settings › Wallet and Onboarding step 1. */
export function WalletSetup({ isAdding = false, onDone, onPhrasePending }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [isPhrasePending, setIsPhrasePending] = useState(false);
  const saved = useAccount((s) => s.wallet.saved);
  const count = useAccount((s) => s.wallet.wallets.length);
  const nameId = useId();
  const [typedName, setTypedName] = useState(`Wallet ${count + 1}`);
  const name = isAdding ? typedName : undefined;

  const trackPhrase = (pending: boolean) => {
    setIsPhrasePending(pending);
    onPhrasePending?.(pending);
  };

  return (
    <Tabs defaultValue="create" onValueChange={() => setError(null)}>
      {isAdding && !isPhrasePending && (
        <div className="flex flex-col gap-2 pb-2">
          <Label htmlFor={nameId}>Name</Label>
          <Input id={nameId} value={typedName} maxLength={WALLET_NAME_MAX} autoComplete="off" spellCheck={false} onChange={(e) => setTypedName(e.target.value)} />
        </div>
      )}
      {!isPhrasePending && (
        <TabsList className="w-full gap-1 p-1 group-data-horizontal/tabs:h-10">
          <TabsTrigger value="create">{saved && !isAdding ? "Reconnect" : "Create"}</TabsTrigger>
          <TabsTrigger value="import">Import</TabsTrigger>
          <TabsTrigger value="watch">Watch-only</TabsTrigger>
        </TabsList>
      )}

      <TabsContent value="create" className="flex flex-col gap-3 pt-2">
        <CreateWallet name={name} onDone={onDone} onError={setError} onPhrasePending={trackPhrase} />
      </TabsContent>
      <TabsContent value="import" className="pt-2">
        <ImportWallet name={name} onDone={onDone} onError={setError} />
      </TabsContent>
      <TabsContent value="watch" className="pt-2">
        <WatchWallet name={name} onDone={onDone} onError={setError} />
      </TabsContent>

      {error && (
        <p role="alert" className="pt-2 text-[12px] text-neg">
          {error}
        </p>
      )}
    </Tabs>
  );
}
