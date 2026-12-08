import { useEffect } from "react";
import { createDefaultBoard } from "@/board/defaultBoard";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { requestPanic } from "@/shell/PanicMenu";
import { handleTradingHotkey } from "@/shell/tradingHotkeys";

/** Global keys (UI.md §7) and the trading hotkeys. Ticket keys (B/S, ⌘↵) live in the Order ticket. */
export function useShortcuts(onCloseBoard: (id: string) => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const boards = useBoards.getState();
      if (e.key === "Escape" && boards.editMode && !document.querySelector("[role=dialog]")) {
        boards.setEditMode(false);
        return;
      }
      if (!e.metaKey) return handleTradingHotkey(e);

      const digit = Number(e.key);
      const shifted = e.shiftKey ? e.key.toLowerCase() : null;
      if (shifted === "x") {
        requestPanic("cancel");
      } else if (shifted === "f") {
        requestPanic("close");
      } else if (digit >= 1 && digit <= 9) {
        const board = boards.boards[digit - 1];
        if (board) boards.setActiveBoard(board.id);
      } else if (e.key === "k") {
        useUi.getState().set({ commandOpen: !useUi.getState().commandOpen });
      } else if (e.key === "e") {
        boards.setEditMode(!boards.editMode);
      } else if (e.key === "\\") {
        useSettings.getState().set({ sidebarOpen: !useSettings.getState().sidebarOpen });
      } else if (e.key === ",") {
        useUi.getState().set({ settingsOpen: true });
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
