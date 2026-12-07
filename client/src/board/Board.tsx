import ReactGridLayout, { useContainerWidth, type Compactor, type LayoutItem } from "react-grid-layout";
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

const overlaps = (a: LayoutItem, b: LayoutItem) =>
  a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;

/**
 * Stored layout = each widget's home spot (where the user last put it), ordered last-placed first.
 * Homes may overlap; what's shown is resolved here. RGL calls compact() mid-gesture with
 * already-shifted positions, so it reads homes from this map, not from its argument.
 */
let homes = new Map<string, LayoutItem>();
let activeId: string | null = null;

/**
 * Free placement without overlap: widgets stay where put (no pull-up into gaps).
 * The widget being dragged/resized wins, then the most recently placed; anything it would cover
 * is pushed down only for as long as it's covered, then returns to its home.
 * (RGL's noCompactor skips collision resolution entirely → widgets stacked on each other.)
 */
const pushDownCompactor: Compactor = {
  type: null,
  allowOverlap: false,
  compact(layout) {
    const rank = (l: LayoutItem) => (l.i === activeId ? -1 : [...homes.keys()].indexOf(l.i));
    const order = [...layout].sort((a, b) => rank(a) - rank(b));
    const placed: LayoutItem[] = [];
    for (const item of order) {
      const home = item.i === activeId ? item : { ...item, ...pick(homes.get(item.i) ?? item) };
      const next = { ...home };
      while (placed.some((p) => overlaps(p, next))) next.y += 1;
      placed.push(next);
    }
    return layout.map((l) => placed.find((p) => p.i === l.i)!);
  },
};

const pick = ({ i, x, y, w, h }: LayoutItem): GridItem => ({ i, x, y, w, h });

const RESIZE_HANDLES =["s", "e", "w", "n", "se", "sw", "ne", "nw"] as const;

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

  homes = new Map(board.layout.map((l) => [l.i, l]));

  const begin = (_: unknown, item: LayoutItem | null) => {
    activeId = item?.i ?? null;
  };
  // Only the moved widget gets a new home (and top priority); others keep theirs.
  const place = (_: unknown, __: unknown, item: LayoutItem | null) => {
    activeId = null;
    if (!item) return;
    useBoards.getState().setLayout([pick(item), ...board.layout.filter((l) => l.i !== item.i)]);
  };

  return (
    <div ref={containerRef} className="relative min-h-0 flex-1 overflow-y-auto pb-2">
      {mounted && (
        <ReactGridLayout
          width={width}
          layout={layout}
          gridConfig={{ ...GRID, rowHeight: compact ? ROW_HEIGHT_COMPACT : ROW_HEIGHT }}
          dragConfig={{ enabled: editMode, handle: ".widget-drag-handle", cancel: "button, input, [role=menuitem]" }}
          resizeConfig={{ enabled: editMode, handles: [...RESIZE_HANDLES] }}
          compactor={pushDownCompactor}
          onDragStart={begin}
          onResizeStart={begin}
          onDragStop={place}
          onResizeStop={place}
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
