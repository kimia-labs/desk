import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { NumericInput } from "@/components/ui/numeric-input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { fundsError } from "@/lib/trading";
import { PACIFICA_MIN_DEPOSIT, PHOENIX_FUNDS_NOTE, depositPacifica, movePhoenixFunds, withdrawPacifica, type FundsAsset } from "@/lib/venueSetup";
import type { Venue } from "@/model";
import { useAccount } from "@/store/account";

export type FundsDirection = "deposit" | "withdraw";

const ASSET_DECIMALS: Record<FundsAsset, number> = { USDC: 6, SOL: 9 };
const PACIFICA_MIN_WITHDRAW = 1;

const useAvailableUsd = (venue: Venue) => useAccount((s) => s.desk?.venues.find((v) => v.venue === venue)?.availableUsd);

/** Empty field keeps the plain verb; anything typed shows why it can't go yet. */
const buttonLabel = (amount: string, reason: string | null, verb: string) => (amount !== "" && reason) || verb;

/** Phoenix deposit/withdraw: amount, fee note, confirm → Touch ID or password (always) → toast with tx link. */
export function PhoenixFundsDialog({ direction, onClose }: { direction: FundsDirection | null; onClose: () => void }) {
  const [asset, setAsset] = useState<FundsAsset>("USDC");
  const [amount, setAmount] = useState("");
  const [isPending, setPending] = useState(false);
  const availableUsd = useAvailableUsd("phoenix");
  const isWithdraw = direction === "withdraw";
  // wallet balances aren't tracked: deposits (and SOL withdrawals) leave the check to the chain
  const available = isWithdraw && asset === "USDC" ? availableUsd : undefined;
  const reason = fundsError(amount, { asset, decimals: ASSET_DECIMALS[asset], available });
  const submit = async () => {
    if (!direction || reason || isPending) return;
    setPending(true);
    const ok = await movePhoenixFunds(direction, asset, amount);
    setPending(false);
    if (!ok) return;
    setAmount("");
    onClose();
  };
  return (
    <Dialog open={direction !== null} onOpenChange={(o) => !o && !isPending && onClose()}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>{isWithdraw ? "Withdraw from Phoenix" : "Deposit to Phoenix"}</DialogTitle>
          <DialogDescription>{PHOENIX_FUNDS_NOTE}</DialogDescription>
        </DialogHeader>
        <div className="flex gap-2">
          <NumericInput decimals={ASSET_DECIMALS[asset]} placeholder="Amount" aria-label="Amount" value={amount} onChange={setAmount} />
          <Select value={asset} onValueChange={(v) => setAsset(v as FundsAsset)}>
            <SelectTrigger className="w-24" aria-label="Asset"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="USDC">USDC</SelectItem>
              <SelectItem value="SOL">SOL</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <DialogFooter>
          <Button variant="ghost" disabled={isPending} onClick={onClose}>Cancel</Button>
          <Button disabled={reason !== null || isPending} onClick={submit}>
            {isPending ? "Signing…" : buttonLabel(amount, reason, isWithdraw ? "Withdraw" : "Deposit")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** Pacifica USDC withdraw to the main wallet ($1 fee, Touch ID or password every time). */
export function PacificaWithdrawForm({ disabled }: { disabled: boolean }) {
  const available = useAvailableUsd("pacifica");
  return <PacificaFundsForm verb="Withdraw" min={PACIFICA_MIN_WITHDRAW} available={available} move={withdrawPacifica} disabled={disabled} />;
}

/** Pacifica USDC deposit from the main wallet (≥ 10 USDC, Touch ID or password every time). */
export function PacificaDepositForm({ disabled }: { disabled: boolean }) {
  return <PacificaFundsForm verb="Deposit" min={PACIFICA_MIN_DEPOSIT} move={depositPacifica} disabled={disabled} />;
}

function PacificaFundsForm(p: { verb: string; min: number; available?: number; move: (amount: string) => Promise<boolean>; disabled: boolean }) {
  const { verb, disabled } = p;
  const [amount, setAmount] = useState("");
  const [isRunning, setRunning] = useState(false);
  const reason = fundsError(amount, { asset: "USDC", decimals: ASSET_DECIMALS.USDC, min: p.min, available: p.available });
  const submit = async () => {
    setRunning(true);
    if (await p.move(amount)) setAmount("");
    setRunning(false);
  };
  return (
    <form
      className="flex gap-1.5"
      onSubmit={(e) => {
        e.preventDefault();
        if (!reason) void submit();
      }}
    >
      <NumericInput
        decimals={ASSET_DECIMALS.USDC}
        value={amount}
        onChange={setAmount}
        placeholder="USDC"
        aria-label={`${verb} amount (USDC)`}
        className="w-24"
        disabled={disabled || isRunning}
      />
      <Button type="submit" variant="secondary" size="sm" disabled={disabled || isRunning || reason !== null}>
        {isRunning ? "Signing…" : buttonLabel(amount, reason, verb)}
      </Button>
    </form>
  );
}
