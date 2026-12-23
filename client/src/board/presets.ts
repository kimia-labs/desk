import { createWidget } from "@/board/defaultBoard";
import { findFreeSlot } from "@/store/boardLayout";
import { newId, useBoards, type Board, type GridItem, type WidgetInstance, type WidgetType } from "@/store/boards";
import { REGISTRY } from "@/widgets/registry";

export const PRESETS = ["Trade", "Token", "Risk", "Discover", "LP"] as const;
export type PresetName = (typeof PRESETS)[number];

/** 15 rows fit the 1100x700 minimum window at the normal 32px row; taller windows stretch the rows. */
export const TRADE_ROWS = 15;

type Slot = { type: WidgetType; w: number; h: number };

export const PRESET_LAYOUTS: Record<PresetName, Slot[]> = {
  Trade: [
    { type: "chart", w: 6, h: 10 },
    { type: "orderbook", w: 3, h: 10 },
    { type: "order-ticket", w: 3, h: TRADE_ROWS },
    { type: "positions", w: 9, h: 5 },
  ],
  Token: [
    { type: "market-header", w: 12, h: 3 },
    { type: "chart", w: 8, h: 16 },
    { type: "token-safety", w: 4, h: 16 },
    { type: "holders", w: 3, h: 10 },
    { type: "smart-money", w: 3, h: 10 },
    { type: "trades", w: 3, h: 10 },
    { type: "buy-sell-pressure", w: 3, h: 10 },
  ],
  Risk: [
    { type: "risk-overview", w: 6, h: 12 },
    { type: "liquidation-watch", w: 6, h: 12 },
    { type: "funding", w: 6, h: 10 },
    { type: "basis", w: 6, h: 10 },
  ],
  Discover: [
    { type: "launch-feed", w: 6, h: 14 },
    { type: "graduation-radar", w: 6, h: 14 },
    { type: "whale-alerts", w: 6, h: 10 },
    { type: "trending", w: 6, h: 10 },
  ],
  LP: [
    { type: "lp-planner", w: 7, h: 16 },
    { type: "lp-positions", w: 5, h: 16 },
  ],
};

/** Built widgets only, each in the first free slot; market widgets join the red link group. */
export function createPresetBoard(name: PresetName, registry = REGISTRY): Board {
  const widgets: WidgetInstance[] = [];
  const layout: GridItem[] = [];
  for (const { type, w, h } of PRESET_LAYOUTS[name]) {
    const module = registry[type];
    if (!module || module.placeholder) continue;
    const widget = createWidget(type, module.usesMarket ? "red" : "none");
    widgets.push(widget);
    layout.push({ i: widget.id, ...findFreeSlot(layout, w, h), w, h });
  }
  return { id: newId("board"), name, widgets, layout, ...(name === "Trade" && { fitRows: TRADE_ROWS }) };
}

/** First run: an editable copy of the Trade board. Saved boards are never touched. */
export function seedFirstBoard() {
  const { boards, addBoard } = useBoards.getState();
  if (boards.length === 0) addBoard(createPresetBoard("Trade"));
}
