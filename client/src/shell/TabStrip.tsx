import { useState, type KeyboardEvent, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { IconLayoutDashboard, IconPin, IconPlus, IconX } from "@tabler/icons-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { CoinIcon, VenueLogo } from "@/components/market";
import { MarketPicker } from "@/board/MarketPicker";
import { createBlankBoard, createDefaultBoard, duplicateBoard } from "@/board/defaultBoard";
import { formatCents, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { FOCUS_RING } from "@/shell/navClasses";
import type { MarketRef } from "@/model";
import { tickerSub, useSubs } from "@/data/connect";
import { useBoards, type Board } from "@/store/boards";
import { findMarket, marketLabel, useMarket } from "@/store/market";
import { REGISTRY } from "@/widgets/registry";

const PIN_LINK = "red";
const ADD_BTN = cn(
  "flex h-[26px] w-10 items-center justify-center rounded-control bg-panel/50 text-muted-foreground hover:bg-panel hover:text-foreground",
  FOCUS_RING,
);

/** Chips: boards (switch, dbl-click rename, ✕ close) and pinned coins (click → red link group). */
export function TabStrip({ onCloseBoard }: { onCloseBoard: (id: string) => void }) {
  const boards = useBoards((s) => s.boards);
  const activeBoardId = useBoards((s) => s.activeBoardId);
  const pinned = useBoards((s) => s.pinned);
  const redMarket = useBoards((s) => s.linkGroups[PIN_LINK]);

  const unpin = (ref: MarketRef) => useBoards.getState().setPinned(pinned.filter((p) => !sameRef(p, ref)));
  const pin = (ref: MarketRef) => !pinned.some((p) => sameRef(p, ref)) && useBoards.getState().setPinned([...pinned, ref]);

  return (
    <div role="tablist" aria-label="Boards and pinned markets" className="flex h-14 shrink-0 gap-2 overflow-x-auto">
      <AnimatePresence initial={false}>
        {boards.map((board) => (
          <BoardChip key={board.id} board={board} active={board.id === activeBoardId} onClose={() => onCloseBoard(board.id)} />
        ))}
        {pinned.map((ref) => (
          <CoinChip key={`${ref.venue}:${ref.symbol}`} market={ref} active={sameRef(ref, redMarket)} onClose={() => unpin(ref)} />
        ))}
      </AnimatePresence>
      <AddMenu onPin={pin} />
    </div>
  );
}

function sameRef(a: MarketRef, b: MarketRef) {
  return a.symbol === b.symbol && a.venue === b.venue;
}

function Chip({ active, icon, title, subtitle, onSelect, onClose, closeLabel, onDoubleClick }: {
  active: boolean;
  icon: ReactNode;
  title: ReactNode;
  subtitle: ReactNode;
  onSelect: () => void;
  onClose: () => void;
  closeLabel: string;
  onDoubleClick?: () => void;
}) {
  return (
    <motion.div
      layout
      initial={{ opacity: 0, scale: 0.96 }}
      animate={{ opacity: 1, scale: 1 }}
      exit={{ opacity: 0, scale: 0.96 }}
      transition={{ duration: 0.18, ease: "easeOut" }}
      className={cn(
        "group flex max-w-[280px] min-w-[180px] flex-1 basis-0 items-center rounded-[18px] pr-3 transition-colors duration-150",
        active ? "skeuo bg-panel" : "bg-panel/50 hover:bg-panel/80",
      )}
    >
      <button
        type="button"
        role="tab"
        aria-selected={active}
        onClick={onSelect}
        onDoubleClick={onDoubleClick}
        className={cn("flex h-full min-w-0 flex-1 items-center gap-3 rounded-[18px] pl-2 text-left", FOCUS_RING)}
      >
        <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-background/60">{icon}</span>
        <span className="flex min-w-0 flex-col">
          <span className="truncate text-[15px] font-medium">{title}</span>
          <span className="truncate text-[12px] text-muted-foreground">{subtitle}</span>
        </span>
      </button>
      <button
        type="button"
        onClick={onClose}
        aria-label={closeLabel}
        className={cn("flex h-7 w-7 shrink-0 items-center justify-center rounded-control text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-panel-2 hover:text-foreground focus-visible:opacity-100", FOCUS_RING)}
      >
        <IconX className="h-4 w-4" aria-hidden />
      </button>
    </motion.div>
  );
}

/** Market a board is "about": its market header's, else its first market widget's. */
function useBoardMarket(board: Board): MarketRef | undefined {
  const widget =
    board.widgets.find((w) => w.type === "market-header") ?? board.widgets.find((w) => REGISTRY[w.type]?.usesMarket);
  const linked = useBoards((s) => (widget && widget.link !== "none" ? s.linkGroups[widget.link] : undefined));
  return linked ?? (widget?.config as { market?: MarketRef } | undefined)?.market;
}

function BoardIcon({ market }: { market?: MarketRef }) {
  if (!market) return <IconLayoutDashboard className="h-5 w-5" aria-hidden />;
  if (market.venue === "jupiter_predict") return <VenueLogo venue={market.venue} size={24} />;
  return <CoinIcon symbol={market.symbol} size={24} />;
}

function BoardChip({ board, active, onClose }: { board: Board; active: boolean; onClose: () => void }) {
  const [editing, setEditing] = useState(false);
  const market = useBoardMarket(board);

  const commit = (name: string) => {
    if (name.trim()) useBoards.getState().renameBoard(board.id, name.trim());
    setEditing(false);
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") commit(e.currentTarget.value);
    if (e.key === "Escape") setEditing(false);
  };

  const title = editing ? (
    <input
      autoFocus
      defaultValue={board.name}
      aria-label="Board name"
      onBlur={(e) => commit(e.target.value)}
      onKeyDown={onKey}
      onClick={(e) => e.stopPropagation()}
      className="w-full rounded-md bg-background/60 px-1 outline-none"
    />
  ) : (
    board.name
  );

  return (
    <Chip
      active={active}
      icon={<BoardIcon market={market} />}
      title={title}
      subtitle={`${board.widgets.length} widgets`}
      onSelect={() => useBoards.getState().setActiveBoard(board.id)}
      onDoubleClick={() => setEditing(true)}
      onClose={onClose}
      closeLabel={`Close board ${board.name}`}
    />
  );
}

function CoinChip({ market, active, onClose }: { market: MarketRef; active: boolean; onClose: () => void }) {
  useMarket((s) => s.ready); // re-render once markets load
  const info = findMarket(market);
  useSubs(info ? [tickerSub(info)] : []);
  const last = useMarket((s) => (info ? s.tickers[info.id]?.last : undefined));
  const price = last === undefined ? "—" : info?.kind === "prediction" ? formatCents(last) : formatUsd(last, info?.decimals);
  const label = marketLabel(market);

  return (
    <Chip
      active={active}
      icon={<CoinIcon symbol={market.symbol} size={24} className="bg-transparent" />}
      title={label}
      subtitle={
        <span className="flex items-center gap-1.5 font-mono">
          {market.venue !== "merged" && <VenueLogo venue={market.venue} size={12} />}
          {price}
        </span>
      }
      onSelect={() => useBoards.getState().setLinkMarket(PIN_LINK, market)}
      onClose={onClose}
      closeLabel={`Unpin ${label}`}
    />
  );
}

function AddMenu({ onPin }: { onPin: (ref: MarketRef) => void }) {
  const { boards, activeBoardId, addBoard } = useBoards.getState();
  const nextName = `Board ${boards.length + 1}`;
  const current = boards.find((b) => b.id === activeBoardId);

  return (
    <div className="flex shrink-0 flex-col gap-1">
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button type="button" aria-label="New board" className={ADD_BTN}>
            <IconPlus className="h-4 w-4" aria-hidden />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem onSelect={() => addBoard(createBlankBoard(nextName))}>New blank board</DropdownMenuItem>
          <DropdownMenuItem disabled={!current} onSelect={() => current && addBoard(duplicateBoard(current, `${current.name} copy`))}>
            Duplicate current board
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => addBoard(createDefaultBoard(nextName))}>New from default</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <MarketPicker onSelect={onPin}>
        <button type="button" aria-label="Pin a market" className={ADD_BTN}>
          <IconPin className="h-4 w-4" aria-hidden />
        </button>
      </MarketPicker>
    </div>
  );
}
