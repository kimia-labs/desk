import type { ReactNode } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

/** Label over value; the dotted label explains the stat on hover/focus. */
export function StatColumn({ label, hint, children }: { label: string; hint: string; children: ReactNode }) {
  return (
    <div className="flex shrink-0 flex-col gap-0.5">
      <Tooltip>
        <TooltipTrigger asChild>
          <span
            tabIndex={0}
            className="w-fit cursor-help text-[11px] text-muted-foreground underline decoration-dotted underline-offset-2 outline-none focus-visible:text-foreground"
          >
            {label}
          </span>
        </TooltipTrigger>
        <TooltipContent className="max-w-60">{hint}</TooltipContent>
      </Tooltip>
      <span className="font-mono text-[12px] font-medium tabular-nums">{children}</span>
    </div>
  );
}
