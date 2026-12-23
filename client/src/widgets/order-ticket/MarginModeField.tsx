import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { source, toErrorDto } from "@/data/source";
import type { MarginMode } from "@/gen";
import { authorize } from "@/lib/touchId";
import { VENUE_LABEL, type Market } from "@/model";
import { readMarginMode } from "@/store/marginMode";
import { Segmented } from "./fields";

export const MODE_LABEL: Record<MarginMode, string> = { cross: "Cross", isolated: "Isolated" };
const MODES = [
  { value: "cross", label: MODE_LABEL.cross },
  { value: "isolated", label: MODE_LABEL.isolated },
];
const MEANING: Record<MarginMode, string> = {
  cross: "Positions share the whole account. A loss here can use all of it before anything is liquidated.",
  isolated: "The position only has the margin you give it. It is liquidated sooner, and the rest of the account is safe.",
};

/** "Cross" chip; opens the choice. Nothing until the venue has said which one is on. */
export function MarginModeField({ market, mode }: { market: Market; mode?: MarginMode }) {
  const [open, setOpen] = useState(false);
  if (!mode) return null;
  if (market.isolatedOnly) return <span className="text-[12px] whitespace-nowrap text-muted-foreground">Isolated only</span>;
  return (
    <>
      <Button type="button" variant="secondary" size="sm" aria-label={`Margin mode ${MODE_LABEL[mode]}, change`} onClick={() => setOpen(true)}>
        {MODE_LABEL[mode]}
      </Button>
      {open && <ModeDialog market={market} now={mode} onClose={() => setOpen(false)} />}
    </>
  );
}

function ModeDialog({ market, now, onClose }: { market: Market; now: MarginMode; onClose: () => void }) {
  const [mode, setMode] = useState(now);
  const [isBusy, setBusy] = useState(false);
  const venue = VENUE_LABEL[market.venue];
  const save = async () => {
    const text = `${MODE_LABEL[mode]} margin for ${market.symbol} on ${venue}`;
    setBusy(true);
    try {
      if (!(await authorize(text))) return;
      await source.setMarginMode(market.venue, market.symbol, mode);
      toast.success(text);
      onClose();
    } catch (e) {
      toast.error(`Margin mode not changed: ${toErrorDto(e).message}`, { duration: Infinity });
    } finally {
      // also after a lost answer: show what the venue has
      await readMarginMode(market);
      setBusy(false);
    }
  };
  return (
    <Dialog open onOpenChange={(o) => !o && !isBusy && onClose()}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>Margin mode</DialogTitle>
          <DialogDescription>
            For {market.symbol} on {venue}. It can only change while you have no position here.
          </DialogDescription>
        </DialogHeader>
        <Segmented label="Margin mode" value={mode} onChange={(v) => setMode(v as MarginMode)} items={MODES} />
        <p className="text-[12px] text-muted-foreground">
          {MEANING[mode]}
          {mode === "isolated" && market.venue === "phoenix" && " Phoenix opens a separate account for it, which can cost a little SOL the first time."}
        </p>
        <DialogFooter>
          <Button variant="ghost" disabled={isBusy} onClick={onClose}>
            Cancel
          </Button>
          <Button disabled={isBusy || mode === now} onClick={() => void save()}>
            {isBusy ? "Saving…" : `Use ${MODE_LABEL[mode].toLowerCase()}`}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
