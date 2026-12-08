import { IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { DesignerDraft } from "@/store/ui";
import { designerSummary } from "./designerLines";

type Props = { draft: DesignerDraft | null; hint: string | null; price: (n: number) => string; onSend: () => void; onDiscard: () => void };

const FLOAT = "absolute bottom-3 left-1/2 z-20 -translate-x-1/2 rounded-control bg-popover/90 text-[12px] shadow-xl backdrop-blur";

/** Floating summary of the designed order: send (through the linked ticket) or discard. */
export function DesignerBar({ draft, hint, price, onSend, onDiscard }: Props) {
  if (hint) return <p className={cn(FLOAT, "pointer-events-none px-3 py-1.5 text-muted-foreground")}>{hint}</p>;
  if (!draft) return null;
  return (
    <div role="toolbar" aria-label="Designed order" className={cn(FLOAT, "flex max-w-[calc(100%-2rem)] items-center gap-2 py-1.5 pr-1.5 pl-3")}>
      <div className="flex min-w-0 flex-col">
        <span className="truncate font-mono tabular-nums">{designerSummary(draft, price)}</span>
        {draft.reason && <span className="truncate text-[11px] text-warn">{draft.reason}</span>}
      </div>
      <Button
        size="xs"
        onClick={onSend}
        disabled={draft.reason !== null}
        title={draft.reason ?? undefined}
        className={cn("font-semibold text-neutral-950", draft.isLong ? "bg-pos hover:bg-pos/90" : "bg-neg hover:bg-neg/90")}
      >
        {draft.isLong ? "Buy" : "Sell"}
      </Button>
      <Button size="icon-xs" variant="ghost" onClick={onDiscard} aria-label="Discard designed order (Esc)" title="Discard (Esc)">
        <IconX aria-hidden />
      </Button>
    </div>
  );
}
