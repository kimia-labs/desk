import { useState } from "react";
import { IconChevronDown } from "@tabler/icons-react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { cn } from "@/lib/utils";
import { TYPE_INFO, TYPE_MENU, typeLabel, type TicketType } from "./orderTypes";

/** "LIMIT · ORDER" button opening the two-column Limit / Market type menu. */
export function TypeMenu({ value, onChange }: { value: TicketType; onChange: (t: TicketType) => void }) {
  const [open, setOpen] = useState(false);
  const pick = (t: TicketType) => {
    onChange(t);
    setOpen(false);
  };
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={`Order type: ${typeLabel(value)}`}
          className="flex h-9 w-full shrink-0 items-center justify-between gap-2 rounded-control bg-background/40 px-3 text-[12px] font-semibold tracking-wide whitespace-nowrap uppercase hover:bg-panel-2"
        >
          <span className="truncate">{typeLabel(value)}</span>
          <IconChevronDown className={cn("h-3.5 w-3.5 text-muted-foreground transition-transform", open && "rotate-180")} aria-hidden />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="grid w-(--radix-popover-trigger-width) min-w-64 grid-cols-2 gap-3">
        {TYPE_MENU.map(({ group, types }) => (
          <div key={group} role="group" aria-label={group} className="flex flex-col gap-0.5">
            <span className="px-2 pb-1 text-[11px] text-muted-foreground uppercase">{group}</span>
            {types.map((t) => (
              <button
                key={t}
                type="button"
                aria-pressed={t === value}
                onClick={() => pick(t)}
                className={cn(
                  "rounded-md px-2 py-1.5 text-left text-[12px] hover:bg-panel-2",
                  t === value ? "bg-panel-2 text-foreground" : "text-muted-foreground",
                )}
              >
                {TYPE_INFO[t].name}
              </button>
            ))}
          </div>
        ))}
      </PopoverContent>
    </Popover>
  );
}
