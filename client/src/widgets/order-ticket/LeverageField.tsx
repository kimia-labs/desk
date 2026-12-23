import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { NumericInput } from "@/components/ui/numeric-input";
import { Slider } from "@/components/ui/slider";
import { Label } from "@/components/ui/label";
import { leverageError } from "@/lib/trading";
import { VENUE_LABEL, type Market } from "@/model";
import { phoenixHasNone, type LeveragePick, type TicketLeverage } from "./leverage";

/** Used when the market doesn't say (venues take whole numbers). */
const FALLBACK_MAX = 20;

/** Leverage control of the ticket and the bracket: shows the venue's setting until the trader picks one. */
export function LeverageSetting({ id, market, lev, hasKey, onPick }: { id: string; market: Market; lev: TicketLeverage; hasKey: boolean; onPick: (pick: LeveragePick) => void }) {
  const isPhoenix = phoenixHasNone(market);
  const unread = lev.isKnown ? undefined : `Not read from ${VENUE_LABEL[market.venue]} yet. Estimates assume ${lev.value}x.`;
  return (
    <div className="flex items-center gap-2">
      <Label htmlFor={`${id}-lev`} className="text-[12px] font-normal text-muted-foreground">
        {isPhoenix ? "Size at" : "Leverage"}
      </Label>
      <LeverageField
        id={`${id}-lev`}
        value={lev.value}
        max={market.maxLeverage}
        symbol={market.symbol}
        label={lev.isKnown || isPhoenix || !hasKey ? undefined : "Venue"}
        note={isPhoenix ? "Phoenix has no leverage setting: this only sizes the order." : unread}
        onChange={(value) => onPick({ marketId: market.id, value })}
      />
    </div>
  );
}

export function LeverageWarning({ lines }: { lines: string[] }) {
  return lines.map((line) => (
    <p key={line} className="text-[11px] text-warn">
      {line}
    </p>
  ));
}

/** Under the control. `lines`: open positions whose leverage the order changes. */
export function LeverageNotes({ market, isAlgo, lines }: { market: Market; isAlgo?: boolean; lines: string[] }) {
  return (
    <>
      {phoenixHasNone(market) && !isAlgo && <p className="text-[11px] text-muted-foreground">Phoenix has no leverage setting</p>}
      <LeverageWarning lines={lines} />
    </>
  );
}

/** "6x" chip; opens Adjust leverage (slider + typed value). Venues take whole numbers. */
function LeverageField(p: { id: string; value: number; max?: number; symbol: string; /** Chip text when the value is only a guess. */ label?: string; note?: string; onChange: (v: number) => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button id={p.id} type="button" variant="secondary" size="sm" className="tabular-nums" title={p.note} aria-label={`Leverage ${p.label ?? `${p.value}x`}, adjust`} onClick={() => setOpen(true)}>
        {p.label ?? `${p.value}x`}
      </Button>
      {open && <AdjustLeverage {...p} onClose={() => setOpen(false)} />}
    </>
  );
}

function AdjustLeverage({ value, max, symbol, note, onChange, onClose }: { value: number; max?: number; symbol: string; note?: string; onChange: (v: number) => void; onClose: () => void }) {
  const top = max ?? FALLBACK_MAX;
  const [text, setText] = useState(String(Math.min(value, top)));
  const n = Number(text);
  const error = text === "" ? "Enter a leverage" : leverageError(n, top);
  const confirm = () => {
    if (error) return;
    onChange(n);
    onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Adjust leverage</DialogTitle>
          <DialogDescription>
            Leverage for {symbol} orders from this ticket. Max on this market: {top}x. Higher leverage means less margin per order and a closer liquidation price.
            {note && ` ${note}`}
          </DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            confirm();
          }}
        >
          <div className="flex items-center gap-4">
            <Slider
              aria-label="Leverage"
              className="flex-1"
              min={1}
              max={top}
              step={1}
              value={[n >= 1 ? Math.min(n, top) : 1]}
              onValueChange={([v]) => setText(String(v))}
            />
            <div className="flex w-20 items-center rounded-md border border-input pr-2 focus-within:ring-1 focus-within:ring-ring">
              <NumericInput
                autoFocus
                aria-label="Leverage value"
                decimals={0}
                value={text}
                onChange={setText}
                className="h-8 border-0 text-right tabular-nums shadow-none focus-visible:ring-0"
              />
              <span className="tabular-nums text-muted-foreground">x</span>
            </div>
          </div>
          {error && text !== "" && (
            <p role="alert" className="text-[12px] text-neg">
              {error}
            </p>
          )}
          <p className="rounded-md border border-neg/40 bg-neg/10 px-3 py-2 text-center text-[12px] text-neg">
            Higher leverage increases the risk of liquidation.
          </p>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={error !== null}>
              Confirm {error ? "" : `${n}x`}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
