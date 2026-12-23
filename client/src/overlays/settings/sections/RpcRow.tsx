import { useEffect, useState, type FormEvent } from "react";
import { IconPlugConnected } from "@tabler/icons-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { PasswordInput } from "@/components/PasswordInput";
import { source } from "@/data/source";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { attempt } from "@/overlays/settings/walletActions";

/** The trader's own Solana RPC. Rust keeps the address and only sends back its host. */
export function RpcRow() {
  const [address, setAddress] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [isBusy, setBusy] = useState(false);
  useEffect(() => void source.rpcGet().then((r) => setAddress(r.address), () => {}), []);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    await attempt(async () => {
      setAddress((await source.rpcSet(draft)).address);
      setDraft("");
      toast.success("Your Solana RPC works. Desk uses it now.");
    });
    setBusy(false);
  };
  const reset = () => void attempt(async () => setAddress((await source.rpcReset()).address));

  return (
    <SettingRow
      icon={IconPlugConnected}
      title="Solana RPC"
      description={`${address === null ? "Desk's own is in use." : `Yours is in use: ${address}.`} Used for swaps, wallet balances, Phoenix and predictions. Your address may hold a key: it stays on this Mac and is never shown in full.`}
      isStacked
    >
      <form onSubmit={save} className="flex items-center gap-1.5">
        <div className="w-72">
          <PasswordInput aria-label="Solana RPC address" placeholder="https://…" autoComplete="off" value={draft} onChange={(e) => setDraft(e.target.value)} />
        </div>
        <Button type="submit" size="sm" variant="secondary" disabled={isBusy || draft.trim() === ""}>
          {isBusy ? "Testing…" : "Test and use"}
        </Button>
        {address !== null && (
          <Button type="button" size="sm" variant="ghost" onClick={reset}>
            Use Desk's
          </Button>
        )}
      </form>
    </SettingRow>
  );
}
