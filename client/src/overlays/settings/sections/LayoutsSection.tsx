import { IconCopyPlus, IconLayoutDashboard, IconPlus } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { createBlankBoard, createDefaultBoard, duplicateBoard } from "@/board/defaultBoard";
import { useActiveBoard, useBoards } from "@/store/boards";
import { SettingRow } from "@/overlays/settings/SettingRow";

const nextBoardName = () => `Board ${useBoards.getState().boards.length + 1}`;

export function LayoutsSection() {
  const boardCount = useBoards((s) => s.boards.length);
  const current = useActiveBoard();
  return (
    <>
      <SettingRow
        icon={IconLayoutDashboard}
        title="Boards"
        description={`${boardCount} open. Switch, rename and delete from LAYOUTS in the top bar. Widgets move by their header and resize from any edge.`}
      />
      <SettingRow icon={IconPlus} title="New board" description="Start from the default layout or an empty board">
        <span className="flex gap-2">
          <Button variant="secondary" size="sm" onClick={() => useBoards.getState().addBoard(createDefaultBoard(nextBoardName()))}>From default</Button>
          <Button variant="secondary" size="sm" onClick={() => useBoards.getState().addBoard(createBlankBoard(nextBoardName()))}>Blank</Button>
        </span>
      </SettingRow>
      <SettingRow icon={IconCopyPlus} title="Duplicate current board" description={current ? `Copies “${current.name}” with its widgets` : "No board open"}>
        <Button
          variant="secondary"
          size="sm"
          disabled={!current}
          onClick={() => current && useBoards.getState().addBoard(duplicateBoard(current, `${current.name} copy`))}
        >
          Duplicate
        </Button>
      </SettingRow>
    </>
  );
}
