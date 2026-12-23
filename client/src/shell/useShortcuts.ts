import { useEffect } from "react";
import { createDefaultBoard } from "@/board/defaultBoard";
import { useBoards } from "@/store/boards";
import { openSettings, useUi } from "@/store/ui";
import { requestPanic } from "@/shell/PanicMenu";
import { handleTradingHotkey } from "@/shell/tradingHotkeys";

/** Keys every window has: panic and Settings. True when it was one. */
function sharedKey(e: KeyboardEvent): boolean {
  const shifted = e.shiftKey ? e.key.toLowerCase() : null;
  if (shifted === "x") void requestPanic("cancel");
  else if (shifted === "f") void requestPanic("close");
  else if (e.key === ",") openSettings();
  else return false;
  return true;
}

/** A popped-out widget's keys. A key press reaches only the window in front, so no hotkey is sent twice. */
export function usePopoutShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.metaKey) return handleTradingHotkey(e);
      if (sharedKey(e)) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** Global keys (UI.md §7) and the trading hotkeys. Ticket keys (B/S, ⌘↵) live in the Order ticket. */
export function useShortcuts(onCloseBoard: (id: string) => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const boards = useBoards.getState();
      if (!e.metaKey) return handleTradingHotkey(e);

      const digit = Number(e.key);
      if (sharedKey(e)) {
        // done
      } else if (digit >= 1 && digit <= 9) {
        const board = boards.boards[digit - 1];
        if (board) boards.setActiveBoard(board.id);
      } else if (e.key === "k") {
        useUi.getState().set({ commandOpen: !useUi.getState().commandOpen });
      } else if (e.key === "t") {
        boards.addBoard(createDefaultBoard(`Board ${boards.boards.length + 1}`));
      } else if (e.key === "w" && boards.activeBoardId) {
        onCloseBoard(boards.activeBoardId);
      } else {
        return;
      }
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCloseBoard]);
}
