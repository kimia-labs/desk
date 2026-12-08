import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { NumericInput } from "@/components/ui/numeric-input";
import { Slider } from "@/components/ui/slider";
import { leverageError } from "@/lib/trading";

/** Used when the market doesn't say (venues take whole numbers). */
const FALLBACK_MAX = 20;

/** "6x" chip; opens Adjust leverage (slider + typed value). Venues take whole numbers. */
export function LeverageField(p: { id: string; value: number; max?: number; symbol: string; onChange: (v: number) => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button id={p.id} type="button" variant="secondary" size="sm" className="font-mono" aria-label={`Leverage ${p.value}x, adjust`} onClick={() => setOpen(true)}>
        {p.value}x
      </Button>
      {open && <AdjustLeverage {...p} onClose={() => setOpen(false)} />}
    </>
  );
}

function AdjustLeverage({ value, max, symbol, onChange, onClose }: { value: number; max?: number; symbol: string; onChange: (v: number) => void; onClose: () => void }) {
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
                className="h-8 border-0 text-right font-mono shadow-none focus-visible:ring-0"
              />
              <span className="font-mono text-muted-foreground">x</span>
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
