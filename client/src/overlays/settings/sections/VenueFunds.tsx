import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { PHOENIX_FUNDS_NOTE, movePhoenixFunds, withdrawPacifica, type FundsAsset } from "@/lib/venueSetup";

export type FundsDirection = "deposit" | "withdraw";

const AMOUNT_RE = /^\d+(\.\d+)?$/;
const PACIFICA_AMOUNT_RE = /^\d+(\.\d{1,6})?$/;
const PACIFICA_MIN_WITHDRAW = 1;

/** Phoenix deposit/withdraw: amount, fee note, confirm → Touch ID (always) → toast with tx link. */
export function PhoenixFundsDialog({ direction, onClose }: { direction: FundsDirection | null; onClose: () => void }) {
  const [asset, setAsset] = useState<FundsAsset>("USDC");
  const [amount, setAmount] = useState("");
  const [isPending, setPending] = useState(false);
  const isValid = AMOUNT_RE.test(amount) && Number(amount) > 0;
  const isWithdraw = direction === "withdraw";
  const submit = async () => {
    if (!direction || !isValid || isPending) return;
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
          <Input inputMode="decimal" placeholder="Amount" aria-label="Amount" value={amount} onChange={(e) => setAmount(e.target.value.trim())} />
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
          <Button disabled={!isValid || isPending} onClick={submit}>
            {isPending ? "Signing…" : isWithdraw ? "Withdraw" : "Deposit"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** Pacifica USDC withdraw to the main wallet ($1 fee, Touch ID every time). */
export function PacificaWithdrawForm({ disabled }: { disabled: boolean }) {
  const [amount, setAmount] = useState("");
  const [isRunning, setRunning] = useState(false);
  const isValid = PACIFICA_AMOUNT_RE.test(amount) && Number(amount) >= PACIFICA_MIN_WITHDRAW;
  const submit = async () => {
    setRunning(true);
    if (await withdrawPacifica(amount)) setAmount("");
    setRunning(false);
  };
  return (
    <form
      className="flex gap-1.5"
      onSubmit={(e) => {
        e.preventDefault();
        if (isValid) void submit();
      }}
    >
      <Input
        value={amount}
        onChange={(e) => setAmount(e.target.value.trim())}
        placeholder="USDC"
        inputMode="decimal"
        aria-label="Withdraw amount (USDC)"
        className="w-24"
        disabled={disabled || isRunning}
      />
      <Button type="submit" variant="secondary" size="sm" disabled={disabled || isRunning || !isValid}>
        Withdraw
      </Button>
    </form>
  );
}
