import { useState, type ReactNode } from "react";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { VenueLogo } from "@/components/market";
import { VENUE_LABEL, type Market, type MarketRef, type Venue } from "@/model";
import { MARKETS } from "@/mock/catalog";

const VENUES: Venue[] = ["pacifica", "phoenix", "jupiter_predict"];
const MERGEABLE = [...new Set(MARKETS.filter((m) => m.kind === "perp").map((m) => m.symbol))];

type Props = {
  value?: MarketRef;
  onSelect: (ref: MarketRef) => void;
  /** true or a reason string shown greyed (UI.md §3) */
  supports?: (market: Market) => true | string;
  allowsMerged?: boolean;
  children: ReactNode;
};

/** Searchable market list grouped by venue. */
export function MarketPicker({ value, onSelect, supports, allowsMerged, children }: Props) {
  const [open, setOpen] = useState(false);
  const pick = (ref: MarketRef) => {
    onSelect(ref);
    setOpen(false);
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent align="start" className="w-80 p-0">
        <Command>
          <CommandInput placeholder="Search markets…" />
          <CommandList>
            <CommandEmpty>No markets match.</CommandEmpty>
            {allowsMerged && (
              <CommandGroup heading="Merged · all venues">
                {MERGEABLE.map((symbol) => (
                  <CommandItem
                    key={`merged-${symbol}`}
                    value={`${symbol} merged`}
                    onSelect={() => pick({ symbol, venue: "merged" })}
                    data-checked={value?.venue === "merged" && value.symbol === symbol}
                  >
                    {symbol} · Merged
                  </CommandItem>
                ))}
              </CommandGroup>
            )}
            {VENUES.map((venue) => (
              <CommandGroup key={venue} heading={VENUE_LABEL[venue]}>
                {MARKETS.filter((m) => m.venue === venue).map((m) => {
                  const support = supports?.(m) ?? true;
                  const disabled = support !== true;
                  return (
                    <CommandItem
                      key={m.id}
                      value={`${m.name} ${m.symbol} ${VENUE_LABEL[venue]}`}
                      disabled={disabled}
                      title={disabled ? support : undefined}
                      onSelect={() => pick({ symbol: m.symbol, venue: m.venue })}
                      data-checked={value?.venue === m.venue && value.symbol === m.symbol}
                    >
                      <VenueLogo venue={venue} />
                      <span className="truncate">{m.name}</span>
                      {disabled && <span className="ml-auto shrink-0 text-[11px] text-faint">{support}</span>}
                    </CommandItem>
                  );
                })}
              </CommandGroup>
            ))}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
