import { useState, type FormEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import type { CopyConfig, CopyFollow } from "@/gen";
import { useSettings } from "@/store/settings";
import { Segmented } from "@/widgets/order-ticket/fields";
import { EMPTY_DRAFT, toConfig, toDraft, type CopyDraft } from "./copyForm";

type Props = {
  /** the follow to change; null = a new one */
  follow: CopyFollow | null;
  onClose: () => void;
  /** Resolves to false when it was refused. */
  onSave: (config: CopyConfig) => Promise<boolean>;
};

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex min-w-0 flex-col gap-1">
      <span className="whitespace-nowrap text-muted-foreground">{label}</span>
      {children}
    </label>
  );
}

export function CopyFormDialog({ follow, onClose, onSave }: Props) {
  const [draft, setDraft] = useState<CopyDraft>(() => (follow ? toDraft(follow.config) : EMPTY_DRAFT));
  const [isBusy, setBusy] = useState(false);
  const spotFee = useSettings((s) => s.spotFee);
  const config = toConfig(draft, spotFee);
  const problem = typeof config === "string" ? config : null;
  const set = (part: Partial<CopyDraft>) => setDraft((d) => ({ ...d, ...part }));
  const number = (key: "size" | "maxTrade" | "maxDay" | "maxOpen" | "maxDrift" | "slippage" | "stopLoss", label: string) => (
    <Field label={label}>
      <Input inputMode="decimal" value={draft[key]} onChange={(e) => set({ [key]: e.target.value.trim() })} />
    </Field>
  );
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (typeof config === "string") return;
    setBusy(true);
    if (await onSave(config)) onClose();
    else setBusy(false);
  };
  const isSolana = draft.source === "solana";

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{follow ? `Limits for ${follow.config.name}` : "Follow a wallet"}</DialogTitle>
          <DialogDescription>
            {isSolana ? "Copies its token swaps. Desk pays with USDC and sells back to USDC." : "Copies its perp trades on your linked Hyperliquid account, with the leverage set there."}
          </DialogDescription>
        </DialogHeader>
        <form onSubmit={submit} className="flex flex-col gap-3 text-[12px]">
          {!follow && (
            <>
              <Segmented
                label="What to follow"
                value={draft.source}
                onChange={(v) => set({ source: v as CopyDraft["source"] })}
                items={[
                  { value: "solana", label: "Solana spot" },
                  { value: "hyperliquid", label: "Hyperliquid perps" },
                ]}
              />
              <Field label="Wallet address">
                <Input value={draft.address} placeholder={isSolana ? "Solana address" : "0x…"} spellCheck={false} onChange={(e) => set({ address: e.target.value })} />
              </Field>
            </>
          )}
          <Field label="Name">
            <Input value={draft.name} maxLength={32} onChange={(e) => set({ name: e.target.value })} />
          </Field>
          <Segmented
            label="Amount per trade"
            value={draft.sizeType}
            onChange={(v) => set({ sizeType: v as CopyDraft["sizeType"] })}
            items={[
              { value: "fixed", label: "Fixed USD" },
              { value: "percent", label: "% of theirs" },
            ]}
          />
          <div className="grid grid-cols-2 gap-2">
            {number("size", draft.sizeType === "fixed" ? "Amount per trade, USD" : "Share of theirs, %")}
            {number("maxTrade", "Most per trade, USD")}
            {number("maxDay", "Most per day, USD")}
            {number("maxOpen", "Most open at once, USD")}
            {number("maxDrift", "Price off theirs, at most %")}
            {number("slippage", "Slippage, %")}
            {!isSolana && number("stopLoss", "Stop-loss, % (empty: none)")}
          </div>
          <label className="flex items-center gap-2">
            <Checkbox checked={draft.copyExits} onCheckedChange={(v) => set({ copyExits: v === true })} />
            {isSolana ? "Also copy their sells" : "Also copy their closes"}
          </label>
          <Field label={isSolana ? "Never buy (mints or tickers)" : "Never open (coins)"}>
            <Input value={draft.blocklist} spellCheck={false} onChange={(e) => set({ blocklist: e.target.value })} />
          </Field>
          <p className="text-muted-foreground">
            The day ends at 00:00 UTC. {isSolana ? "Tokens in thin pools, with a freeze authority, flagged by Jupiter or hard to sell are skipped." : "USD is the full position size, not the margin. The stop-loss covers the whole position, at that distance from its average entry. A change counts from the next copied open: positions already open keep what they have. With a stop-loss set, coins you also hold yourself are skipped."} Sells and closes use only what was copied from this wallet.
          </p>
          <DialogFooter className="items-center">
            {problem && draft.address !== "" && <span className="mr-auto text-warn">{problem}</span>}
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={problem !== null || isBusy}>
              {follow ? "Save limits" : "Add, switched off"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
