import { useState, type FormEvent } from "react";
import { IconPlus, IconWallet } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { shortKey } from "@/lib/format";
import type { WalletInfo } from "@/model";
import { WALLET_NAME_MAX, WalletSetup } from "@/overlays/WalletSetup";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { renameWallet, switchWallet } from "@/overlays/settings/walletActions";
import { useAccount } from "@/store/account";

/** Every wallet on this Mac: switch, rename, add. Removing works on the one in use. */
export function WalletList() {
  const wallets = useAccount((s) => s.wallet.wallets);
  const [isAdding, setAdding] = useState(false);
  if (wallets.length === 0) return null;
  return (
    <>
      {wallets.map((w) => (
        <WalletRow key={w.id} wallet={w} />
      ))}
      <SettingRow icon={IconPlus} title="Add a wallet" description="Create, import or watch another one. Each has its own venue links, trade keys and algos. One password opens them all.">
        <Button variant="secondary" size="sm" onClick={() => setAdding(true)}>Add wallet</Button>
      </SettingRow>
      <Dialog open={isAdding} onOpenChange={setAdding}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Add a wallet</DialogTitle>
            <DialogDescription>Desk switches to it right away and locks the current one.</DialogDescription>
          </DialogHeader>
          <WalletSetup isAdding onDone={() => setAdding(false)} />
        </DialogContent>
      </Dialog>
    </>
  );
}

function WalletRow({ wallet }: { wallet: WalletInfo }) {
  const [isRenaming, setRenaming] = useState(false);
  const isShown = useAccount((s) => s.wallet.pubkey === wallet.pubkey);
  const details = [shortKey(wallet.pubkey), wallet.kind === "watch_only" && "watch-only", wallet.needsBackup && "not backed up: export the key"].filter(Boolean);
  return (
    <SettingRow icon={IconWallet} title={wallet.name} description={details.join(" · ")}>
      {isRenaming ? (
        <RenameForm wallet={wallet} onDone={() => setRenaming(false)} />
      ) : (
        <div className="flex items-center gap-2">
          <Button variant="ghost" size="sm" aria-label={`Rename ${wallet.name}`} onClick={() => setRenaming(true)}>Rename</Button>
          {isShown ? (
            <span className="px-2 text-[12px] text-muted-foreground">In use</span>
          ) : (
            <Button variant="secondary" size="sm" aria-label={`Use ${wallet.name}`} onClick={() => void switchWallet(wallet)}>Use</Button>
          )}
        </div>
      )}
    </SettingRow>
  );
}

function RenameForm({ wallet, onDone }: { wallet: WalletInfo; onDone: () => void }) {
  const [name, setName] = useState(wallet.name);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await renameWallet(wallet.id, name)) onDone();
  };
  return (
    <form onSubmit={submit} className="flex items-center gap-2">
      <Input aria-label="Wallet name" autoFocus className="w-36" value={name} maxLength={WALLET_NAME_MAX} autoComplete="off" spellCheck={false} onChange={(e) => setName(e.target.value)} />
      <Button type="submit" size="sm" disabled={!name.trim()}>Save</Button>
      <Button type="button" variant="ghost" size="sm" onClick={onDone}>Cancel</Button>
    </form>
  );
}
