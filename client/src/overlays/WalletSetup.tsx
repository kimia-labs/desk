import { useState } from "react";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useAccount } from "@/store/account";
import { CreateWallet } from "@/overlays/walletSetup/CreateWallet";
import { ImportWallet } from "@/overlays/walletSetup/ImportWallet";
import { WatchWallet } from "@/overlays/walletSetup/WatchWallet";

type Props = {
  onDone?: () => void;
  /** true while a just-created wallet's recovery phrase is not yet confirmed */
  onPhrasePending?: (pending: boolean) => void;
};

/** Create / Import / Watch-only. Used by Settings › Wallet and Onboarding step 1. */
export function WalletSetup({ onDone, onPhrasePending }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [isPhrasePending, setIsPhrasePending] = useState(false);
  const saved = useAccount((s) => s.wallet.saved);

  const trackPhrase = (pending: boolean) => {
    setIsPhrasePending(pending);
    onPhrasePending?.(pending);
  };

  return (
    <Tabs defaultValue="create" onValueChange={() => setError(null)}>
      {!isPhrasePending && (
        <TabsList className="w-full">
          <TabsTrigger value="create">{saved ? "Reconnect" : "Create"}</TabsTrigger>
          <TabsTrigger value="import">Import</TabsTrigger>
          <TabsTrigger value="watch">Watch-only</TabsTrigger>
        </TabsList>
      )}

      <TabsContent value="create" className="flex flex-col gap-3 pt-2">
        <CreateWallet onDone={onDone} onError={setError} onPhrasePending={trackPhrase} />
      </TabsContent>
      <TabsContent value="import" className="pt-2">
        <ImportWallet onDone={onDone} onError={setError} />
      </TabsContent>
      <TabsContent value="watch" className="pt-2">
        <WatchWallet onDone={onDone} onError={setError} />
      </TabsContent>

      {error && (
        <p role="alert" className="pt-2 text-[12px] text-neg">
          {error}
        </p>
      )}
    </Tabs>
  );
}
