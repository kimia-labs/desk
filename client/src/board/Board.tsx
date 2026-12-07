import ReactGridLayout, { noCompactor, useContainerWidth } from "react-grid-layout";
import "react-grid-layout/css/styles.css";
import "react-resizable/css/styles.css";
import { AnimatePresence, motion } from "motion/react";
import { IconPlus } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { WidgetFrame } from "@/board/WidgetFrame";
import { createDefaultBoard } from "@/board/defaultBoard";
import { useActiveBoard, useBoards, type Board as BoardModel, type GridItem } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { REGISTRY } from "@/widgets/registry";

const GRID = { cols: 12, margin: [8, 8] as [number, number], containerPadding: [0, 0] as [number, number] };
const ROW_HEIGHT = 32;
const ROW_HEIGHT_COMPACT = 28;

const RESIZE_HANDLES = ["s", "e", "w", "n", "se", "sw", "ne", "nw"] as const;

export function Board() {
  const board = useActiveBoard();
  if (!board) return <NoBoard />;
  if (board.widgets.length === 0) return <EmptyBoard />;
  return <Grid board={board} />;
}

/** Own component so useContainerWidth measures a container that exists on mount. */
function Grid({ board }: { board: BoardModel }) {
  const editMode = useBoards((s) => s.editMode);
  const compact = useSettings((s) => s.compact);
  const { width, containerRef, mounted } = useContainerWidth();

  const layout = board.layout.map((item) => {
    const type = board.widgets.find((w) => w.id === item.i)?.type;
    const min = type ? REGISTRY[type]?.minSize : undefined;
    return { ...item, minW: min?.w, minH: min?.h };
  });

  // RGL reports extra keys (minW, moved…); store only position.
  const saveLayout = (next: readonly GridItem[]) =>
    useBoards.getState().setLayout(next.map(({ i, x, y, w, h }) => ({ i, x, y, w, h })));

  return (
    <div ref={containerRef} className="relative min-h-0 flex-1 overflow-y-auto pb-2">
      {mounted && (
        <ReactGridLayout
          width={width}
          layout={layout}
          gridConfig={{ ...GRID, rowHeight: compact ? ROW_HEIGHT_COMPACT : ROW_HEIGHT }}
          dragConfig={{ enabled: editMode, handle: ".widget-drag-handle", cancel: "button, input, [role=menuitem]" }}
          resizeConfig={{ enabled: editMode, handles: [...RESIZE_HANDLES] }}
          // free placement: widgets stay where dropped (no pull-up into gaps), still never overlap
          compactor={noCompactor}
          onLayoutChange={saveLayout}
        >
          {board.widgets.map((widget) => {
            const module = REGISTRY[widget.type];
            return <div key={widget.id}>{module && <WidgetFrame widget={widget} module={module} />}</div>;
          })}
        </ReactGridLayout>
      )}
      <AnimatePresence>{editMode && <AddWidgetButton />}</AnimatePresence>
    </div>
  );
}

function AddWidgetButton() {
  return (
    <motion.div
      className="fixed right-8 bottom-8 z-20"
      initial={{ opacity: 0, y: 16 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: 16 }}
      transition={{ duration: 0.18, ease: "easeOut" }}
    >
      <Button className="h-11 rounded-chip px-5 shadow-xl" onClick={() => useUi.getState().set({ widgetPaletteOpen: true })}>
        <IconPlus aria-hidden /> Add widget
      </Button>
    </motion.div>
  );
}

function EmptyBoard() {
  const loadDefault = () => {
    const template = createDefaultBoard();
    const { activeBoardId, boards } = useBoards.getState();
    useBoards.setState({
      boards: boards.map((b) => (b.id === activeBoardId ? { ...b, widgets: template.widgets, layout: template.layout } : b)),
    });
  };
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-4 rounded-panel bg-panel">
      <p className="text-[15px] font-medium">Add your first widget</p>
      <div className="flex gap-2">
        <Button onClick={() => useUi.getState().set({ widgetPaletteOpen: true })}>
          <IconPlus aria-hidden /> Add widget
        </Button>
        <Button variant="secondary" onClick={loadDefault}>
          Load default layout
        </Button>
      </div>
    </div>
  );
}

function NoBoard() {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-4 rounded-panel bg-panel">
      <p className="text-[15px] font-medium">No boards open</p>
      <Button onClick={() => useBoards.getState().addBoard(createDefaultBoard())}>New board from default</Button>
    </div>
  );
}
