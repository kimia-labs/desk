import { useEffect, useState } from "react";
import ReactGridLayout, { useContainerWidth, type Compactor, type LayoutItem } from "react-grid-layout";
import "react-grid-layout/css/styles.css";
import "react-resizable/css/styles.css";
import { IconPlus } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { WidgetFrame } from "@/board/WidgetFrame";
import { createDefaultBoard } from "@/board/defaultBoard";
import { followResizedEdge, undoCollisionPush } from "@/board/splitter";
import { useActiveBoard, useBoards, type Board as BoardModel, type GridItem } from "@/store/boards";
import { BOARD_COLS, fitRowHeight } from "@/store/boardLayout";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { REGISTRY } from "@/widgets/registry";

const GRID = { cols: BOARD_COLS, margin: [8, 8] as [number, number], containerPadding: [0, 0] as [number, number] };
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
let isResizing = false;

/** Where a widget other than the active one wants to be: its home, or following the resized edge. */
function wantedSpot(item: LayoutItem, layout: readonly LayoutItem[]): LayoutItem {
  const home = { ...item, ...pick(homes.get(item.i) ?? item) };
  const activeHome = activeId ? homes.get(activeId) : undefined;
  const active = layout.find((l) => l.i === activeId);
  if (!isResizing || !activeHome || !active) return home;
  return followResizedEdge(activeHome, undoCollisionPush(activeHome, active), home);
}

/** The active widget as the user means it: a resize never shoves it down (see undoCollisionPush). */
function activeSpot(item: LayoutItem): LayoutItem {
  const home = homes.get(item.i);
  return isResizing && home ? undoCollisionPush(home, item) : { ...item };
}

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
      const next = item.i === activeId ? activeSpot(item) : wantedSpot(item, layout);
      while (placed.some((p) => overlaps(p, next))) next.y += 1;
      placed.push(next);
    }
    return layout.map((l) => placed.find((p) => p.i === l.i)!);
  },
};

const pick = ({ i, x, y, w, h }: LayoutItem): GridItem => ({ i, x, y, w, h });

const RESIZE_HANDLES = ["s", "e", "w", "n", "se", "sw", "ne", "nw"] as const;

export function Board() {
  const board = useActiveBoard();
  if (!board) return <NoBoard />;
  if (board.widgets.length === 0) return <EmptyBoard />;
  return <Grid board={board} />;
}

/** Own component so useContainerWidth measures a container that exists on mount. */
function Grid({ board }: { board: BoardModel }) {
  const compact = useSettings((s) => s.compact);
  const { width, containerRef, mounted } = useContainerWidth();
  const [height, setHeight] = useState(0);
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, [containerRef]);
  const rowHeight = board.fitRows
    ? fitRowHeight(height, board.fitRows, GRID.margin[1], ROW_HEIGHT_COMPACT)
    : compact
      ? ROW_HEIGHT_COMPACT
      : ROW_HEIGHT;

  const layout = board.layout.map((item) => {
    const type = board.widgets.find((w) => w.id === item.i)?.type;
    const min = type ? REGISTRY[type]?.minSize : undefined;
    return { ...item, minW: min?.w, minH: min?.h };
  });

  homes = new Map(layout.map((l) => [l.i, l]));

  const beginDrag = (_: unknown, item: LayoutItem | null) => {
    activeId = item?.i ?? null;
    isResizing = false;
  };
  const beginResize = (_: unknown, item: LayoutItem | null) => {
    activeId = item?.i ?? null;
    isResizing = true;
  };
  // The moved widget gets a new home (and top priority); on resize, neighbours on the shared edge too.
  const settle = (item: LayoutItem | null, wasResize: boolean) => {
    activeId = null;
    isResizing = false;
    if (!item) return;
    const home = homes.get(item.i);
    const final = wasResize && home ? undoCollisionPush(home, item) : item;
    const follow = (l: LayoutItem) => (wasResize && home ? followResizedEdge(home, final, l) : l);
    const others = layout.filter((l) => l.i !== item.i).map((l) => pick(follow(l)));
    useBoards.getState().setLayout([pick(final), ...others]);
  };
  const endDrag = (_: unknown, __: unknown, item: LayoutItem | null) => settle(item, false);
  const endResize = (_: unknown, __: unknown, item: LayoutItem | null) => settle(item, true);

  return (
    <div ref={containerRef} className="relative min-h-0 flex-1 overflow-y-auto">
      {mounted && (
        <ReactGridLayout
          width={width}
          layout={layout}
          gridConfig={{ ...GRID, rowHeight }}
          dragConfig={{ enabled: true, handle: ".widget-drag-handle", cancel: "button, input, [role=menuitem]" }}
          resizeConfig={{ enabled: true, handles: [...RESIZE_HANDLES] }}
          compactor={pushDownCompactor}
          onDragStart={beginDrag}
          onResizeStart={beginResize}
          onDragStop={endDrag}
          onResizeStop={endResize}
        >
          {board.widgets.map((widget) => {
            const module = REGISTRY[widget.type];
            return <div key={widget.id}>{module && <WidgetFrame widget={widget} module={module} />}</div>;
          })}
        </ReactGridLayout>
      )}
    </div>
  );
}

const openWidgetPalette = () => useUi.getState().set({ widgetPaletteOpen: true });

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
        <Button onClick={openWidgetPalette}>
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
