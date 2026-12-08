import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { MarketRef } from "@/model";
import { persistStorage } from "@/lib/persist";

export type LinkColor = "none" | "red" | "blue" | "green" | "yellow";
export const LINK_COLORS: LinkColor[] = ["none", "red", "blue", "green", "yellow"];

export type WidgetType =
  | "chart"
  | "orderbook"
  | "trades"
  | "market-header"
  | "funding"
  | "oi"
  | "liquidations"
  | "watchlist"
  | "screener"
  | "event-card"
  | "event-explorer"
  | "balances"
  | "positions"
  | "open-orders"
  | "fills"
  | "order-ticket"
  | "news"
  | "calendar";

export type WidgetInstance = {
  id: string;
  type: WidgetType;
  link: LinkColor;
  config: Record<string, unknown>;
};

export type GridItem = { i: string; x: number; y: number; w: number; h: number };

export type Board = { id: string; name: string; widgets: WidgetInstance[]; layout: GridItem[] };

type BoardsStore = {
  boards: Board[];
  activeBoardId: string | null;
  editMode: boolean;
  linkGroups: Record<Exclude<LinkColor, "none">, MarketRef>;
  /** coin chips in the tab strip (board chips come from `boards`) */
  pinned: MarketRef[];
  /** last clicked widget; ⌘K "jump to market" targets its link group */
  focusedWidgetId: string | null;
  /** Widget just added/duplicated/restored: the board scrolls to it and highlights it once. */
  placedWidgetId: string | null;
  clearPlaced: () => void;

  setEditMode: (on: boolean) => void;
  setActiveBoard: (id: string) => void;
  addBoard: (board: Board) => void;
  renameBoard: (id: string, name: string) => void;
  deleteBoard: (id: string) => void;
  setLayout: (layout: GridItem[]) => void;
  addWidget: (widget: WidgetInstance, size: { w: number; h: number }) => void;
  updateWidget: (id: string, patch: Partial<WidgetInstance>) => void;
  removeWidget: (id: string) => void;
  /** Undo for removeWidget: puts the widget back on its board at its old spot. */
  restoreWidget: (widget: WidgetInstance, item: GridItem, boardId: string) => void;
  duplicateWidget: (id: string) => void;
  setLinkMarket: (link: LinkColor, market: MarketRef) => void;
  setPinned: (pinned: MarketRef[]) => void;
  focusWidget: (id: string) => void;
};

export const newId = (prefix: string) => `${prefix}-${crypto.randomUUID().slice(0, 8)}`;

/** First free row below every widget (grid has no auto-compaction, so new widgets go here). */
const bottomOf = (layout: GridItem[]) => layout.reduce((max, l) => Math.max(max, l.y + l.h), 0);

const overlaps = (a: GridItem, b: GridItem) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;

/** Slides every widget up into free space (top-down), keeping its column. Used after a removal. */
export function compactUp(layout: GridItem[]): GridItem[] {
  const placed: GridItem[] = [];
  for (const item of [...layout].sort((a, b) => a.y - b.y || a.x - b.x)) {
    const next = { ...item };
    while (next.y > 0 && !placed.some((p) => overlaps(p, { ...next, y: next.y - 1 }))) next.y -= 1;
    placed.push(next);
  }
  return layout.map((l) => placed.find((p) => p.i === l.i)!);
}

function withoutMarketHeader(board: Board): Board {
  const removed = new Set(board.widgets.filter((w) => w.type === "market-header").map((w) => w.id));
  if (removed.size === 0) return board;
  return {
    ...board,
    widgets: board.widgets.filter((w) => !removed.has(w.id)),
    layout: compactUp(board.layout.filter((l) => !removed.has(l.i))),
  };
}

function updateActive(s: BoardsStore, fn: (b: Board) => Board): Partial<BoardsStore> {
  return { boards: s.boards.map((b) => (b.id === s.activeBoardId ? fn(b) : b)) };
}

export const useBoards = create<BoardsStore>()(
  persist(
    (set) => ({
      boards: [],
      activeBoardId: null,
      editMode: false,
      linkGroups: {
        red: { symbol: "SOL", venue: "phoenix" },
        blue: { symbol: "BTC", venue: "pacifica" },
        green: { symbol: "ETH", venue: "phoenix" },
        yellow: { symbol: "HYPE", venue: "pacifica" },
      },
      pinned: [
        { symbol: "SOL", venue: "phoenix" },
        { symbol: "BTC", venue: "pacifica" },
        { symbol: "HYPE", venue: "pacifica" },
      ],
      focusedWidgetId: null,
      placedWidgetId: null,
      clearPlaced: () => set({ placedWidgetId: null }),

      setEditMode: (editMode) => set({ editMode }),
      setActiveBoard: (activeBoardId) => set({ activeBoardId }),
      addBoard: (board) => set((s) => ({ boards: [...s.boards, board], activeBoardId: board.id })),
      renameBoard: (id, name) => set((s) => ({ boards: s.boards.map((b) => (b.id === id ? { ...b, name } : b)) })),
      deleteBoard: (id) =>
        set((s) => {
          const boards = s.boards.filter((b) => b.id !== id);
          const activeBoardId = s.activeBoardId === id ? (boards[0]?.id ?? null) : s.activeBoardId;
          return { boards, activeBoardId };
        }),
      setLayout: (layout) => set((s) => updateActive(s, (b) => ({ ...b, layout }))),
      addWidget: (widget, size) =>
        set((s) => ({
          ...updateActive(s, (b) => ({
            ...b,
            widgets: [...b.widgets, widget],
            layout: [...b.layout, { i: widget.id, x: 0, y: bottomOf(b.layout), ...size }],
          })),
          placedWidgetId: widget.id,
        })),
      updateWidget: (id, patch) =>
        set((s) => updateActive(s, (b) => ({ ...b, widgets: b.widgets.map((w) => (w.id === id ? { ...w, ...patch } : w)) }))),
      removeWidget: (id) =>
        set((s) =>
          updateActive(s, (b) => ({
            ...b,
            widgets: b.widgets.filter((w) => w.id !== id),
            layout: compactUp(b.layout.filter((l) => l.i !== id)),
          })),
        ),
      restoreWidget: (widget, item, boardId) =>
        set((s) => ({
          boards: s.boards.map((b) =>
            b.id !== boardId || b.widgets.some((w) => w.id === widget.id)
              ? b
              : // layout first = top priority, so it reclaims its home spot
                { ...b, widgets: [...b.widgets, widget], layout: [item, ...b.layout] },
          ),
          placedWidgetId: widget.id,
        })),
      duplicateWidget: (id) =>
        set((s) => {
          const source = s.boards.find((b) => b.id === s.activeBoardId)?.widgets.find((w) => w.id === id);
          if (!source) return s;
          const copyId = newId(source.type);
          return {
            ...updateActive(s, (b) => {
              const item = b.layout.find((l) => l.i === id);
              if (!item) return b;
              return {
                ...b,
                widgets: [...b.widgets, { ...source, id: copyId, config: { ...source.config } }],
                layout: [...b.layout, { ...item, i: copyId, y: bottomOf(b.layout) }],
              };
            }),
            placedWidgetId: copyId,
          };
        }),
      setLinkMarket: (link, market) =>
        set((s) => (link === "none" ? s : { linkGroups: { ...s.linkGroups, [link]: market } })),
      setPinned: (pinned) => set({ pinned }),
      focusWidget: (focusedWidgetId) => set({ focusedWidgetId }),
    }),
    {
      name: "boards",
      storage: persistStorage,
      partialize: (s) => ({ boards: s.boards, activeBoardId: s.activeBoardId, linkGroups: s.linkGroups, pinned: s.pinned }),
      // v1: market header folded into the chart's stats strip (ui-brief C0)
      version: 1,
      migrate: (state, version) => {
        const s = state as Pick<BoardsStore, "boards">;
        return version < 1 ? { ...s, boards: s.boards.map(withoutMarketHeader) } : s;
      },
    },
  ),
);

export function useActiveBoard() {
  return useBoards((s) => s.boards.find((b) => b.id === s.activeBoardId) ?? null);
}

/** Link colour of a widget instance on the active board. */
export function useWidgetLink(id: string): LinkColor {
  return useBoards(
    (s) => s.boards.find((b) => b.id === s.activeBoardId)?.widgets.find((w) => w.id === id)?.link ?? "none",
  );
}

/** Market a widget shows: its link group's market, or its own config when unlinked. */
export function useWidgetMarket(widget: WidgetInstance): MarketRef | undefined {
  const group = useBoards((s) => (widget.link === "none" ? undefined : s.linkGroups[widget.link]));
  return group ?? (widget.config.market as MarketRef | undefined);
}
