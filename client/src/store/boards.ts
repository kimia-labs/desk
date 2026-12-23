import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { MarketRef } from "@/model";
import { keepSame, persistStorage } from "@/lib/persist";
import type { Frame } from "@/lib/windows";
import { compactUp, findFreeSlot, trimTopGap } from "@/store/boardLayout";

export type LinkColor = "none" | "red" | "blue" | "green" | "yellow";
export const LINK_COLORS: LinkColor[] = ["none", "red", "blue", "green", "yellow"];

export type WidgetType =
  | "chart"
  | "orderbook"
  | "trades"
  | "market-header"
  | "funding"
  | "funding-arb"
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
  | "algos"
  | "news"
  | "calendar"
  | "dom"
  | "market"
  | "aggr"
  | "tickers"
  | "margin"
  | "activity"
  | "cli"
  | "complex-orders"
  | "trollbox"
  | "token-safety"
  | "risk-overview"
  | "best-price"
  | "whale-alerts"
  | "buy-sell-pressure"
  | "launch-feed"
  | "graduation-radar"
  | "holders"
  | "smart-money"
  | "wallet-tracker"
  | "liquidation-watch"
  | "alerts"
  | "lp-planner"
  | "lp-positions"
  | "rwa-premium"
  | "basis"
  | "sector-moves"
  | "virtuals"
  | "trending"
  | "copy-trading";

export type WidgetInstance = {
  id: string;
  type: WidgetType;
  link: LinkColor;
  config: Record<string, unknown>;
};

export type GridItem = { i: string; x: number; y: number; w: number; h: number };

export type Board = {
  id: string;
  name: string;
  widgets: WidgetInstance[];
  layout: GridItem[];
  /** One-screen boards: this many rows fill the window, so nothing scrolls. Absent = fixed row height. */
  fitRows?: number;
};

/** A widget in its own window: off its board, and back to its old spot when the window closes. */
export type PoppedWidget = { widget: WidgetInstance; item: GridItem; boardId: string; frame?: Frame };

type BoardsStore = {
  boards: Board[];
  popped: PoppedWidget[];
  activeBoardId: string | null;
  linkGroups: Record<Exclude<LinkColor, "none">, MarketRef>;
  /** last clicked widget; ⌘K "jump to market" targets its link group */
  focusedWidgetId: string | null;
  /** Widget just added/duplicated/restored: the board scrolls to it and highlights it once. */
  placedWidgetId: string | null;
  clearPlaced: () => void;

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
  popOut: (id: string) => void;
  /** Undo for popOut; on the open board when its own is gone. */
  putBack: (id: string) => void;
  setPoppedFrame: (id: string, frame: Frame) => void;
  setLinkMarket: (link: LinkColor, market: MarketRef) => void;
  focusWidget: (id: string) => void;
};

export const newId = (prefix: string) => `${prefix}-${crypto.randomUUID().slice(0, 8)}`;

function withoutMarketHeader(board: Board): Board {
  const removed = new Set(board.widgets.filter((w) => w.type === "market-header").map((w) => w.id));
  if (removed.size === 0) return board;
  return {
    ...board,
    widgets: board.widgets.filter((w) => !removed.has(w.id)),
    layout: compactUp(board.layout.filter((l) => !removed.has(l.i))),
  };
}

/** Every widget on screen: the open board's and those in their own window. */
export const openWidgets = (s: Pick<BoardsStore, "boards" | "activeBoardId" | "popped">): WidgetInstance[] => [
  ...(s.boards.find((b) => b.id === s.activeBoardId)?.widgets ?? []),
  ...s.popped.map((p) => p.widget),
];

function updateActive(s: BoardsStore, fn: (b: Board) => Board): Partial<BoardsStore> {
  return { boards: s.boards.map((b) => (b.id === s.activeBoardId ? fn(b) : b)) };
}

export const useBoards = create<BoardsStore>()(
  persist(
    (set, get) => ({
      boards: [],
      popped: [],
      activeBoardId: null,
      linkGroups: {
        red: { symbol: "SOL", venue: "phoenix" },
        blue: { symbol: "BTC", venue: "pacifica" },
        green: { symbol: "ETH", venue: "phoenix" },
        yellow: { symbol: "HYPE", venue: "pacifica" },
      },
      focusedWidgetId: null,
      placedWidgetId: null,
      clearPlaced: () => set({ placedWidgetId: null }),

      setActiveBoard: (activeBoardId) => set({ activeBoardId }),
      addBoard: (board) => set((s) => ({ boards: [...s.boards, board], activeBoardId: board.id })),
      renameBoard: (id, name) => set((s) => ({ boards: s.boards.map((b) => (b.id === id ? { ...b, name } : b)) })),
      deleteBoard: (id) =>
        set((s) => {
          const boards = s.boards.filter((b) => b.id !== id);
          const activeBoardId = s.activeBoardId === id ? (boards[0]?.id ?? null) : s.activeBoardId;
          return { boards, activeBoardId };
        }),
      setLayout: (layout) => set((s) => updateActive(s, (b) => ({ ...b, layout: trimTopGap(layout) }))),
      addWidget: (widget, size) =>
        set((s) => ({
          ...updateActive(s, (b) => ({
            ...b,
            widgets: [...b.widgets, widget],
            layout: [...b.layout, { i: widget.id, ...findFreeSlot(b.layout, size.w, size.h), ...size }],
          })),
          placedWidgetId: widget.id,
        })),
      updateWidget: (id, patch) =>
        set((s) =>
          s.popped.some((p) => p.widget.id === id)
            ? { popped: s.popped.map((p) => (p.widget.id === id ? { ...p, widget: { ...p.widget, ...patch } } : p)) }
            : updateActive(s, (b) => ({ ...b, widgets: b.widgets.map((w) => (w.id === id ? { ...w, ...patch } : w)) })),
        ),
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
                layout: [...b.layout, { ...item, i: copyId, ...findFreeSlot(b.layout, item.w, item.h) }],
              };
            }),
            placedWidgetId: copyId,
          };
        }),
      popOut: (id) =>
        set((s) => {
          const board = s.boards.find((b) => b.id === s.activeBoardId);
          const [widget, item] = [board?.widgets.find((w) => w.id === id), board?.layout.find((l) => l.i === id)];
          if (!board || !widget || !item) return s;
          return {
            ...updateActive(s, (b) => ({ ...b, widgets: b.widgets.filter((w) => w.id !== id), layout: b.layout.filter((l) => l.i !== id) })),
            popped: [...s.popped, { widget, item, boardId: board.id }],
          };
        }),
      putBack: (id) => {
        const entry = get().popped.find((p) => p.widget.id === id);
        if (!entry) return;
        const { boards, activeBoardId, restoreWidget } = get();
        const home = boards.find((b) => b.id === entry.boardId) ?? boards.find((b) => b.id === activeBoardId);
        // no board to go to: it stays popped out until there is one
        if (!home) return;
        restoreWidget(entry.widget, entry.item, home.id);
        set((s) => ({ popped: s.popped.filter((p) => p.widget.id !== id) }));
      },
      setPoppedFrame: (id, frame) => set((s) => ({ popped: s.popped.map((p) => (p.widget.id === id ? { ...p, frame } : p)) })),
      setLinkMarket: (link, market) =>
        set((s) => (link === "none" ? s : { linkGroups: { ...s.linkGroups, [link]: market } })),
      focusWidget: (focusedWidgetId) => set({ focusedWidgetId }),
    }),
    {
      name: "boards",
      storage: persistStorage,
      partialize: (s) => ({ boards: s.boards, popped: s.popped, activeBoardId: s.activeBoardId, linkGroups: s.linkGroups }),
      merge: (saved, current) => {
        const next = (saved ?? {}) as Partial<BoardsStore>;
        const { boards, popped, linkGroups } = current;
        return { ...current, ...next, ...keepSame({ boards, popped, linkGroups }, { boards: next.boards ?? boards, popped: next.popped ?? popped, linkGroups: next.linkGroups ?? linkGroups }) };
      },
      // v1: market header folded into the chart's stats strip (ui-brief C0). v2: pinned coin chips removed (ui-brief-3).
      // v3: empty rows above the first widget dropped (blank strip under the top nav).
      version: 3,
      migrate: (state, version) => {
        const s = state as Pick<BoardsStore, "boards"> & { pinned?: unknown };
        const v1 = version < 1 ? { ...s, boards: s.boards.map(withoutMarketHeader) } : { ...s };
        delete v1.pinned;
        return { ...v1, boards: v1.boards.map((b) => ({ ...b, layout: trimTopGap(b.layout) })) };
      },
    },
  ),
);

export function useActiveBoard() {
  return useBoards((s) => s.boards.find((b) => b.id === s.activeBoardId) ?? null);
}

/** Link colour of a widget instance on the active board or in its own window. */
export function useWidgetLink(id: string): LinkColor {
  return useBoards(
    (s) => openWidgets(s).find((w) => w.id === id)?.link ?? "none",
  );
}

/** Market a widget shows: its link group's market, or its own config when unlinked. */
export function useWidgetMarket(widget: WidgetInstance): MarketRef | undefined {
  const group = useBoards((s) => (widget.link === "none" ? undefined : s.linkGroups[widget.link]));
  return group ?? (widget.config.market as MarketRef | undefined);
}
