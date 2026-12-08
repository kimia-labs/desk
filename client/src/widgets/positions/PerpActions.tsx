import { useState, type ReactNode } from "react";
import { IconDots } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { useSubs } from "@/data/connect";
import { formatNumber } from "@/lib/format";
import { closePosition, placeLimitAtBest, reversePosition } from "@/lib/tradeActions";
import type { Position } from "@/model";
import { marketById, useMarket } from "@/store/market";

/** Reduce-only partial closes sent without a dialog; 100% is the caller's Close dialog. */
const PARTIAL_FRACTIONS = [0.25, 0.5];
const DEFAULT_DECIMALS = 2;

const marketIdOf = (p: Position) => `${p.venue}:${p.symbol}`;
const sizeText = (size: number) => formatNumber(size, size < 1 ? 4 : 2);

/** 25 / 50% close, the Close button (children), and a menu with Limit @ best and Reverse. */
export function PerpActions({ position, children }: { position: Position; children: ReactNode }) {
  const [busy, setBusy] = useState(false);
  const [reversing, setReversing] = useState(false);
  const name = marketById(marketIdOf(position))?.name ?? position.symbol;
  const opposite = position.side === "long" ? "short" : "long";
  const size = sizeText(position.size);

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    try {
      await action();
    } finally {
      setBusy(false);
    }
  };

  return (
    <span className="inline-flex items-center gap-1">
      {PARTIAL_FRACTIONS.map((fraction) => (
        <Button
          key={fraction}
          size="xs"
          variant="ghost"
          disabled={busy}
          aria-label={`Close ${fraction * 100}% ${name} ${position.side}`}
          onClick={() => void run(() => closePosition(position, fraction))}
        >
          {fraction * 100}%
        </Button>
      ))}
      {children}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button size="icon-xs" variant="ghost" disabled={busy} aria-label={`More actions ${name} ${position.side}`} className="text-muted-foreground">
            <IconDots aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align="end"
          onCloseAutoFocus={(e) => {
            if (reversing) e.preventDefault();
          }}
        >
          <LimitAtBestItem position={position} onPick={(price) => void run(() => placeLimitAtBest(position, price))} />
          <DropdownMenuItem onSelect={() => setReversing(true)}>Reverse</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <ConfirmDialog
        open={reversing}
        onOpenChange={setReversing}
        title={`Reverse ${name} ${position.side} ${size} → ${opposite} ${size}?`}
        description="Market-closes the position, then opens the other side at the same size once the close has filled."
        confirmLabel="Reverse"
        onConfirm={() => void run(() => reversePosition(position))}
      />
    </span>
  );
}

/** Mounted only while the menu is open, so the depth-1 book is subscribed on demand. */
function LimitAtBestItem({ position, onPick }: { position: Position; onPick: (price: number) => void }) {
  const isLong = position.side === "long";
  useSubs([{ type: "book", venue: position.venue, symbol: position.symbol, depth: 1 }]);
  const best = useMarket((s) => {
    const book = s.books[marketIdOf(position)];
    return isLong ? book?.asks[0]?.price : book?.bids[0]?.price;
  });
  const decimals = marketById(marketIdOf(position))?.decimals ?? DEFAULT_DECIMALS;
  return (
    <DropdownMenuItem disabled={best === undefined} onSelect={() => best !== undefined && onPick(best)}>
      Limit @ best {isLong ? "ask" : "bid"}
      {best === undefined ? null : <span className="ml-auto font-mono tabular-nums text-muted-foreground">{formatNumber(best, decimals)}</span>}
    </DropdownMenuItem>
  );
}
