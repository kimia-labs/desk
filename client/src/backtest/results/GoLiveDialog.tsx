import { useEffect, useState } from "react";
import { marketOf } from "@/components/StrategyRunRow";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import type { StrategyRun } from "@/gen";
import { formatUsd } from "@/lib/format";
import { marketById } from "@/store/market";
import { useAccount } from "@/store/account";
import { useSession } from "@/store/session";
import { goLive, syncAuth } from "@/store/strategyRuns";
import { defaultLimits, limitsOf, type LimitsForm } from "./limits";

/** The one confirmation before real orders: market, venue and every limit. Rust checks them again. */
export function GoLiveDialog({ run, onClose }: { run: StrategyRun; onClose: () => void }) {
  const maxLeverage = marketById(run.spec.markets[0])?.maxLeverage ?? 1;
  const [form, setForm] = useState<LimitsForm>(() => defaultLimits(run.spec.capital));
  const [isBusy, setBusy] = useState(false);
  const mode = useSession((s) => s.mode);
  const wallet = useAccount((s) => s.wallet.wallets.find((w) => w.active)?.name);
  const limits = limitsOf(form, maxLeverage);
  useEffect(() => void syncAuth().catch(() => {}), []);
  const isEveryTrade = mode.mode === "every_trade";

  const confirm = async () => {
    if (!limits) return;
    setBusy(true);
    const ok = await goLive(run.id, limits);
    setBusy(false);
    if (ok) onClose();
  };
  const field = (key: keyof LimitsForm, label: string, props: { min?: number; max?: number; decimals?: number; placeholder?: string }) => (
    <div className="flex flex-col gap-1">
      <Label htmlFor={`live-${key}`} className="text-[12px] text-muted-foreground">
        {label}
      </Label>
      <NumericInput id={`live-${key}`} value={form[key]} onChange={(v) => setForm((f) => ({ ...f, [key]: v }))} {...props} />
    </div>
  );

  return (
    <Dialog open onOpenChange={(open) => !open && !isBusy && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Trade {run.spec.strategy} with real money?</DialogTitle>
          <DialogDescription>
            It places market orders for <b className="font-medium text-foreground">{marketOf(run)}</b> by itself, once per closed {run.spec.interval} bar, sized for {formatUsd(run.spec.capital, 0)} of capital{wallet && <>, with <b className="font-medium text-foreground">{wallet}</b></>}.
          </DialogDescription>
        </DialogHeader>
        <div className="grid grid-cols-2 gap-3">
          {field("maxPositionUsd", "Max position (USD)", { min: 1 })}
          {field("maxDailyLossUsd", "Max daily loss (USD)", { min: 1 })}
          {field("leverage", `Leverage (max ${maxLeverage}x)`, { min: 1, max: maxLeverage, decimals: 0 })}
          {field("maxOrdersPerHour", "Max orders per hour", { min: 1, max: 60, decimals: 0 })}
          {field("stopLossPct", "Stop on the venue (% from entry)", { min: 0.1, max: 50, placeholder: "Off" })}
        </div>
        <ul className="flex list-disc flex-col gap-1 pl-4 text-[12px] text-muted-foreground">
          <li>It only runs while Desk is open and this Mac is awake. If Desk quits, locks or loses data it pauses, and only you can resume it.</li>
          <li>An open position stays open when it pauses, stops or hits a limit. A stop on the venue works even then.</li>
          <li>The strategy's own stop and limit orders are only checked when a bar closes, not inside it.</li>
          <li>Hitting a limit stops it. Don't trade this market by hand meanwhile: that pauses it.</li>
          {mode.mode === "session" && mode.minutes !== null && (
            <li className="text-warn">Desk locks after {mode.minutes} min without activity, and that pauses the strategy. Choose "until quit" in Settings, Trading to avoid it.</li>
          )}
        </ul>
        {isEveryTrade && (
          <p role="alert" className="text-[12px] text-neg">
            Touch ID is set to ask for every trade, so nobody could approve its orders. Change it in Settings, Trading.
          </p>
        )}
        <DialogFooter>
          <Button variant="ghost" onClick={onClose} disabled={isBusy}>
            Cancel
          </Button>
          <Button variant="destructive" onClick={() => void confirm()} disabled={!limits || isBusy || isEveryTrade}>
            {isBusy ? "Starting…" : "Go live with real money"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
