import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { source, toErrorDto } from "@/data/source";
import { formatNumber, formatUsd } from "@/lib/format";
import { approved } from "@/lib/tradeActions";
import { availableFor, estLiq, maintMarginOf } from "@/lib/trading";
import { VENUE_LABEL, type Position } from "@/model";
import { useAccount } from "@/store/account";
import { marketById } from "@/store/market";
import { AmountField, Segmented } from "@/widgets/order-ticket/fields";
import { canTakeOut, liqWithMargin, marginMoveError } from "./isolatedMargin";

type Direction = "add" | "remove";
const DIRECTIONS = [
  { value: "add", label: "Add" },
  { value: "remove", label: "Remove" },
];
const CENTS = 0.01;

/** Moves money between the account and an isolated position. */
export function MarginDialog({ position: p, onClose }: { position: Position; onClose: () => void }) {
  const [direction, setDirection] = useState<Direction>("add");
  const [amount, setAmount] = useState("");
  const [isBusy, setBusy] = useState(false);
  const account = useAccount((s) => s.desk?.venues.find((v) => v.venue === p.venue));
  const market = marketById(`${p.venue}:${p.symbol}`);
  const free = availableFor(account, p.symbol);
  const isAdd = direction === "add";
  const usd = (isAdd ? 1 : -1) * (Number(amount) || 0);
  const error = marginMoveError(p, usd, free);
  const liq = (at: number | null | undefined) => (at === undefined ? "—" : at === null ? "None" : formatNumber(at, market?.decimals ?? 2));
  const after = usd === 0 || error ? undefined : liqWithMargin(p, usd, (q) => estLiq({ account: account && { ...account, positions: [q] }, maintOf: () => maintMarginOf(market), symbol: q.symbol, side: q.side === "short" ? "short" : "long", size: 0, price: q.mark }));

  const send = async () => {
    const text = `${isAdd ? "Add" : "Remove"} ${formatUsd(Math.abs(usd))} margin ${isAdd ? "to" : "from"} ${p.symbol} ${p.side} on ${VENUE_LABEL[p.venue]}`;
    setBusy(true);
    try {
      if (!(await approved(text))) return;
      await source.moveMargin(p.venue, p.symbol, p.side, String(usd));
      toast.success(text);
      onClose();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind !== "unknown") return void toast.error(`${text} failed: ${err.message}`, { duration: Infinity });
      // it may have moved: a second try could move it twice
      toast.warning(`${text}: not confirmed. Check the position's margin before you try again.`, { duration: Infinity });
      onClose();
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open onOpenChange={(o) => !o && !isBusy && onClose()}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>
            Margin · {market?.name ?? p.symbol} {p.side}
          </DialogTitle>
          <DialogDescription>
            This position is isolated: only its own margin backs it. {canTakeOut(p.venue) ? "" : `${VENUE_LABEL[p.venue]} can't take margin out of an open position.`}
          </DialogDescription>
        </DialogHeader>
        {canTakeOut(p.venue) && <Segmented label="Direction" value={direction} onChange={(v) => setDirection(v as Direction)} items={DIRECTIONS} />}
        <AmountField
          id="margin-amount"
          label={isAdd ? "Add" : "Remove"}
          aside={isAdd && free !== undefined ? `Available ${formatUsd(free)}` : undefined}
          value={amount}
          placeholder="0.00"
          onChange={setAmount}
          step={1}
          decimals={2}
          suffix={<span className="text-muted-foreground">USD</span>}
        />
        <dl className="grid grid-cols-2 gap-y-1.5 text-[12px]">
          <dt className="text-muted-foreground">Margin</dt>
          <dd className="text-right tabular-nums">
            {formatUsd(p.margin)}
            {Math.abs(usd) >= CENTS && ` → ${formatUsd(Math.max(0, p.margin + usd))}`}
          </dd>
          <dt className="text-muted-foreground">Liq. price</dt>
          <dd className="text-right tabular-nums">
            {p.liqPx ? liq(p.liqPx) : "None"}
            {usd !== 0 && ` → ${liq(after)}`}
          </dd>
        </dl>
        {!isAdd && <p className="text-[12px] text-warn">Less margin brings the liquidation price closer.</p>}
        <DialogFooter>
          <Button variant="ghost" disabled={isBusy} onClick={onClose}>
            Cancel
          </Button>
          <Button disabled={isBusy || error !== null} onClick={() => void send()}>
            {isBusy ? "Sending…" : (error ?? `${isAdd ? "Add" : "Remove"} ${formatUsd(Math.abs(usd))}`)}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
