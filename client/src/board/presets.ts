import { createWidget } from "@/board/defaultBoard";
import { findFreeSlot } from "@/store/boardLayout";
import { newId, type Board, type GridItem, type WidgetInstance, type WidgetType } from "@/store/boards";
import { REGISTRY } from "@/widgets/registry";

export const PRESETS = ["Token", "Risk", "Discover", "LP"] as const;
export type PresetName = (typeof PRESETS)[number];

type Slot = { type: WidgetType; w: number; h: number };

export const PRESET_LAYOUTS: Record<PresetName, Slot[]> = {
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
  return { id: newId("board"), name, widgets, layout };
}
