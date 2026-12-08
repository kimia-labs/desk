import { newId, type Board, type GridItem, type LinkColor, type WidgetInstance, type WidgetType } from "@/store/boards";
import { REGISTRY } from "@/widgets/registry";

// UI.md §5. Read-only template: every call returns a fresh editable copy.
// No market-header: the chart shows those stats as an overlay strip (C0).
const LAYOUT: { type: WidgetType; link: LinkColor; x: number; y: number; w: number; h: number }[] = [
  { type: "watchlist", link: "red", x: 0, y: 0, w: 3, h: 15 },
  { type: "chart", link: "red", x: 3, y: 0, w: 6, h: 15 },
  { type: "orderbook", link: "red", x: 9, y: 0, w: 3, h: 15 },
  { type: "positions", link: "none", x: 0, y: 15, w: 8, h: 7 },
  { type: "order-ticket", link: "red", x: 8, y: 15, w: 4, h: 14 },
  { type: "news", link: "red", x: 0, y: 22, w: 4, h: 8 },
  { type: "event-card", link: "none", x: 4, y: 22, w: 4, h: 8 },
];

export function createWidget(type: WidgetType, link: LinkColor = "none"): WidgetInstance {
  const module = REGISTRY[type];
  return { id: newId(type), type, link, config: structuredClone(module?.defaultConfig ?? {}) };
}

export function createDefaultBoard(name = "Default"): Board {
  const widgets: WidgetInstance[] = [];
  const layout: GridItem[] = [];
  for (const { type, link, ...pos } of LAYOUT) {
    const widget = createWidget(type, link);
    widgets.push(widget);
    layout.push({ i: widget.id, ...pos });
  }
  return { id: newId("board"), name, widgets, layout };
}

export function createBlankBoard(name: string): Board {
  return { id: newId("board"), name, widgets: [], layout: [] };
}

export function duplicateBoard(source: Board, name: string): Board {
  const idMap = new Map(source.widgets.map((w) => [w.id, newId(w.type)]));
  return {
    id: newId("board"),
    name,
    widgets: source.widgets.map((w) => ({ ...w, id: idMap.get(w.id)!, config: structuredClone(w.config) })),
    layout: source.layout.map((l) => ({ ...l, i: idMap.get(l.i)! })),
  };
}
