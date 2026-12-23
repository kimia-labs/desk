import { useState } from "react";
import { toast } from "sonner";
import { IconCopy, IconDownload, IconLogout, IconPlugConnected, IconTrash, IconWallet } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { shortKey } from "@/lib/format";
import type { WalletStorage } from "@/model";
import { useAccount } from "@/store/account";
import { WalletSetup } from "@/overlays/WalletSetup";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { disconnectWallet, exportSecret, reconnectWallet, removeWallet } from "@/overlays/settings/walletActions";
import { RemoveWalletDialog } from "@/overlays/settings/sections/RemoveWalletDialog";
import { WalletList } from "@/overlays/settings/sections/WalletList";
import { SecretDialog } from "@/overlays/settings/sections/SecretDialog";

const STORAGE_LABEL: Record<WalletStorage, string> = {
  file: "Encrypted on this Mac, opened with your password or Touch ID",
  keychain: "Stored in macOS Keychain",
};

/** The wallet in use, then every wallet on this Mac. */
export function WalletSection() {
  return (
    <>
      <CurrentWallet />
      <WalletList />
    </>
  );
}

function CurrentWallet() {
  const wallet = useAccount((s) => s.wallet);
  const walletLoaded = useAccount((s) => s.walletLoaded);
  if (!walletLoaded) {
    return <SettingRow icon={IconWallet} title="Wallet" description={<span role="status">Looking for your wallet…</span>} />;
  }
  if (wallet.pubkey && wallet.kind !== "none") {
    return <ConnectedWallet pubkey={wallet.pubkey} isWatchOnly={wallet.kind === "watch_only"} storage={STORAGE_LABEL[wallet.storage]} />;
  }
  if (wallet.saved) return <SavedWallet pubkey={wallet.saved} hasKey={wallet.savedKind === "key"} />;
  return (
    <SettingRow icon={IconWallet} title="Connect a wallet" description="Create a new wallet, import one, or watch a public key" isStacked>
      <WalletSetup />
    </SettingRow>
  );
}

/** Export + Remove, shared by the connected and the disconnected-but-saved wallet. */
function useWalletRemoval() {
  const [isConfirming, setConfirming] = useState(false);
  const [secret, setSecret] = useState<string | null>(null);
  const exportKey = async () => setSecret((await exportSecret()) ?? null);
  const remove = async () => {
    if (await removeWallet()) toast.info("Wallet removed");
  };
  return { isConfirming, setConfirming, secret, setSecret, exportKey, remove };
}

function ConnectedWallet({ pubkey, isWatchOnly, storage }: { pubkey: string; isWatchOnly: boolean; storage: string }) {
  const removal = useWalletRemoval();
  const copy = async () => {
    await navigator.clipboard.writeText(pubkey);
    toast.success("Public key copied");
  };

  return (
    <>
      <SettingRow
        icon={IconWallet}
        title={isWatchOnly ? "Watch-only wallet" : "Local keypair"}
        description={isWatchOnly ? "Public key only, can't sign" : storage}
      >
        <Button variant="secondary" size="sm" onClick={copy} aria-label="Copy public key">
          <span className="font-mono">{shortKey(pubkey)}</span> <IconCopy aria-hidden />
        </Button>
      </SettingRow>
      {!isWatchOnly && (
        <SettingRow icon={IconDownload} title="Export secret key" description="Always asks for Touch ID or your password">
          <Button variant="secondary" size="sm" onClick={removal.exportKey}>Export</Button>
        </SettingRow>
      )}
      <SettingRow icon={IconLogout} title="Disconnect" description="Stop using this wallet. The key stays on this Mac so you can reconnect.">
        <Button variant="secondary" size="sm" onClick={() => void disconnectWallet()}>Disconnect</Button>
      </SettingRow>
      <RemoveRow removal={removal} canExport={!isWatchOnly} />
    </>
  );
}

/** `hasKey`: a saved secret (Export works); false for a saved watch-only pubkey. */
function SavedWallet({ pubkey, hasKey }: { pubkey: string; hasKey: boolean }) {
  const removal = useWalletRemoval();
  const reconnect = async () => {
    if (await reconnectWallet()) toast.success("Wallet reconnected");
  };

  return (
    <>
      <SettingRow icon={IconPlugConnected} title="Saved wallet" description={`${shortKey(pubkey)} is still on this Mac. Reconnect to use it again.`}>
        <Button size="sm" onClick={reconnect}>Reconnect {shortKey(pubkey)}</Button>
      </SettingRow>
      <RemoveRow removal={removal} canExport={hasKey} />
    </>
  );
}

function RemoveRow({ removal, canExport }: { removal: ReturnType<typeof useWalletRemoval>; canExport: boolean }) {
  const needsBackup = useAccount((s) => s.wallet.wallets.some((w) => w.active && w.needsBackup));
  return (
    <>
      <SettingRow icon={IconTrash} title="Remove wallet" description="Deletes the key from this Mac forever">
        <Button variant="destructive" size="sm" onClick={() => removal.setConfirming(true)}>Remove</Button>
      </SettingRow>
      <RemoveWalletDialog
        open={removal.isConfirming}
        onOpenChange={removal.setConfirming}
        canExport={canExport}
        needsBackup={needsBackup}
        onExport={() => void removal.exportKey()}
        onRemove={() => void removal.remove()}
      />
      <SecretDialog secret={removal.secret} onClose={() => removal.setSecret(null)} />
    </>
  );
}
