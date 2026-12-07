import { useEffect } from "react";
import { createDefaultBoard } from "@/board/defaultBoard";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";

/** Global keys (UI.md §7). Ticket keys (B/S, ⌘↵) live in the Order ticket. */
export function useShortcuts(onCloseBoard: (id: string) => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const boards = useBoards.getState();
      if (e.key === "Escape" && boards.editMode && !document.querySelector("[role=dialog]")) {
        boards.setEditMode(false);
        return;
      }
      if (!e.metaKey) return;

      const digit = Number(e.key);
      if (digit >= 1 && digit <= 9) {
        const board = boards.boards[digit - 1];
        if (board) boards.setActiveBoard(board.id);
      } else if (e.key === "k") {
        useUi.getState().set({ commandOpen: !useUi.getState().commandOpen });
      } else if (e.key === "e") {
        boards.setEditMode(!boards.editMode);
      } else if (e.key === "\\") {
        useSettings.getState().set({ sidebarOpen: !useSettings.getState().sidebarOpen });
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
