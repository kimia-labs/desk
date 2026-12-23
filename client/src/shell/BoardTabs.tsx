import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { IconCheck, IconChevronDown, IconPlus, IconX } from "@tabler/icons-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { createAllWidgetsBoard, createBlankBoard, createDefaultBoard, duplicateBoard } from "@/board/defaultBoard";
import { PRESETS, createPresetBoard } from "@/board/presets";
import { cn } from "@/lib/utils";
import { useBoards, type Board } from "@/store/boards";
import { useUi } from "@/store/ui";
import { FOCUS_RING } from "@/shell/navClasses";

const SHORTCUT_SLOTS = 9;
/** Characters that fit the narrowest tab (80px). */
const SHORT_NAME = 7;
const TEXT_BTN = cn(
  "flex h-7 shrink-0 items-center gap-1 rounded-md px-2 text-[11px] font-semibold tracking-wide text-muted-foreground uppercase transition-colors duration-150 hover:bg-panel hover:text-foreground",
  FOCUS_RING,
);

const nextBoardName = () => `Board ${useBoards.getState().boards.length + 1}`;
const addDefaultBoard = () => useBoards.getState().addBoard(createDefaultBoard(nextBoardName()));
const showBoard = (id: string) => {
  useBoards.getState().setActiveBoard(id);
  useUi.getState().set({ view: "board" });
};

type Props = { onCloseBoard: (id: string) => void };

/** Top-nav board row: `MAIN | Default ×  + NEW  LAYOUTS▾`. Double-click a tab to rename. */
export function BoardTabs({ onCloseBoard }: Props) {
  const boards = useBoards((s) => s.boards);
  const activeBoardId = useBoards((s) => s.activeBoardId);
  const isBoardView = useUi((s) => s.view === "board");
  const [renamingId, setRenamingId] = useState<string | null>(null);

  return (
    <div className="flex min-w-0 items-center gap-1">
      <button type="button" onClick={() => useUi.getState().set({ view: "board" })} aria-label="Show boards" className={cn(TEXT_BTN, isBoardView && "text-foreground max-xl:hidden")}>
        Main
      </button>
      <span className={cn("mx-1 h-4 w-px shrink-0 bg-line", isBoardView && "max-xl:hidden")} aria-hidden />
      <div role="tablist" aria-label="Boards" className="flex min-w-0 items-center gap-0.5 overflow-x-auto">
        {boards.map((board) => (
          <BoardTab
            key={board.id}
            board={board}
            isActive={isBoardView && board.id === activeBoardId}
            isRenaming={renamingId === board.id}
            onRename={setRenamingId}
            onClose={() => onCloseBoard(board.id)}
          />
        ))}
      </div>
      <button type="button" onClick={addDefaultBoard} aria-label="New board" className={TEXT_BTN}>
        <IconPlus className="h-3.5 w-3.5" aria-hidden /> <span className="max-xl:hidden">New</span>
      </button>
      <LayoutsMenu onRename={setRenamingId} onCloseBoard={onCloseBoard} />
    </div>
  );
}

type TabProps = {
  board: Board;
  isActive: boolean;
  isRenaming: boolean;
  onRename: (id: string | null) => void;
  onClose: () => void;
};

function BoardTab({ board, isActive, isRenaming, onRename, onClose }: TabProps) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (isActive) ref.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [isActive]);
  const commit = (name: string) => {
    if (name.trim()) useBoards.getState().renameBoard(board.id, name.trim());
    onRename(null);
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") commit(e.currentTarget.value);
    if (e.key === "Escape") onRename(null);
  };

  return (
    <div
      ref={ref}
      className={cn(
        "group flex h-7 items-center rounded-md pr-0.5 text-[12px] transition-colors duration-150",
        isActive ? "skeuo bg-panel text-foreground" : "text-muted-foreground hover:bg-panel/60 hover:text-foreground",
        // long names give way first; what still does not fit scrolls
        isActive || isRenaming || board.name.length <= SHORT_NAME ? "shrink-0" : "min-w-20",
      )}
    >
      {isRenaming ? (
        <input
          autoFocus
          defaultValue={board.name}
          aria-label="Board name"
          onBlur={(e) => commit(e.target.value)}
          onKeyDown={onKey}
          className="h-6 w-28 rounded bg-background/60 px-2 outline-none"
        />
      ) : (
        <button
          type="button"
          role="tab"
          aria-selected={isActive}
          onClick={() => showBoard(board.id)}
          onDoubleClick={() => onRename(board.id)}
          className={cn("h-full min-w-0 max-w-28 truncate rounded-md pr-1 pl-2.5 xl:max-w-40", FOCUS_RING)}
        >
          {board.name}
        </button>
      )}
      <button
        type="button"
        onClick={onClose}
        aria-label={`Close board ${board.name}`}
        className={cn(
          "flex h-5 w-5 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-panel-2 hover:text-foreground focus-visible:opacity-100",
          isActive ? "opacity-100" : "opacity-0 group-hover:opacity-100",
          FOCUS_RING,
        )}
      >
        <IconX className="h-3 w-3" aria-hidden />
      </button>
    </div>
  );
}

function LayoutsMenu({ onRename, onCloseBoard }: { onRename: (id: string) => void; onCloseBoard: (id: string) => void }) {
  const boards = useBoards((s) => s.boards);
  const activeBoardId = useBoards((s) => s.activeBoardId);
  const current = boards.find((b) => b.id === activeBoardId);
  // rename starts after the menu hands focus back, so the tab's input keeps it
  const pendingRename = useRef<string | null>(null);
  const startPendingRename = (e: Event) => {
    if (!pendingRename.current) return;
    e.preventDefault();
    onRename(pendingRename.current);
    pendingRename.current = null;
  };

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button type="button" className={TEXT_BTN}>
          Layouts <IconChevronDown className="h-3.5 w-3.5" aria-hidden />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-60" onCloseAutoFocus={startPendingRename}>
        <DropdownMenuLabel className="text-[11px]">Boards</DropdownMenuLabel>
        {boards.map((b, i) => (
          <DropdownMenuItem key={b.id} onSelect={() => showBoard(b.id)}>
            <IconCheck className={cn(b.id !== activeBoardId && "invisible")} aria-hidden />
            <span className="truncate">{b.name}</span>
            {i < SHORTCUT_SLOTS && <DropdownMenuShortcut>⌘{i + 1}</DropdownMenuShortcut>}
          </DropdownMenuItem>
        ))}
        {current && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuLabel className="truncate text-[11px]">{current.name}</DropdownMenuLabel>
            <DropdownMenuItem onSelect={() => (pendingRename.current = current.id)}>Rename</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => useBoards.getState().addBoard(duplicateBoard(current, `${current.name} copy`))}>
              Duplicate
            </DropdownMenuItem>
            <DropdownMenuItem variant="destructive" onSelect={() => onCloseBoard(current.id)}>
              Delete
              <DropdownMenuShortcut>⌘W</DropdownMenuShortcut>
            </DropdownMenuItem>
          </>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={addDefaultBoard}>
          New from default
          <DropdownMenuShortcut>⌘T</DropdownMenuShortcut>
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => useBoards.getState().addBoard(createBlankBoard(nextBoardName()))}>New blank board</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => useBoards.getState().addBoard(createAllWidgetsBoard())}>New with all widgets</DropdownMenuItem>
        {PRESETS.map((name) => (
          <DropdownMenuItem key={name} onSelect={() => useBoards.getState().addBoard(createPresetBoard(name))}>
            New {name} board
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
