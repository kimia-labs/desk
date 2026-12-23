import type { PriceAxisTickContext, Vela } from "@luxalgo/vela";

// Vela draws every line's label at the right end, just above its line, so labels of nearby prices land on
// each other. This picks a free spot per label for the current zoom.

/** Vela's line height for "small" drawing text (12px * 1.4, rounded) and its label gap. */
const LABEL_PX = 17;
const LABEL_GAP_PX = 4;
const MAX_LIFT = 4;

export type PriceView = Pick<PriceAxisTickContext, "priceToY" | "height">;
/** `lift` = whole label heights further away from the line. */
export type LabelSlot = { side: "above" | "below"; lift: number };

const DEFAULT_SLOT: LabelSlot = { side: "above", lift: 0 };
const SLOTS: LabelSlot[] = Array.from({ length: MAX_LIFT + 1 }, (_, lift) => [
  { side: "above" as const, lift },
  { side: "below" as const, lift },
]).flat();

const topOf = (y: number, { side, lift }: LabelSlot) =>
  side === "above" ? y - LABEL_GAP_PX - (lift + 1) * LABEL_PX : y + LABEL_GAP_PX + lift * LABEL_PX;

/**
 * Top line first: nearest slot inside the pane that covers no placed label and no other line, else one
 * that covers no label. shortcut: 10 slots per line, a denser stack overlaps again; merge labels if users hit it.
 */
export function placeLabels(lines: { id: string; price: number }[], view: PriceView | null): Map<string, LabelSlot> {
  const slots = new Map(lines.map((l) => [l.id, DEFAULT_SLOT]));
  if (!view) return slots;
  const visible = lines.map((l) => ({ id: l.id, y: view.priceToY(l.price) })).filter((l) => l.y >= 0 && l.y <= view.height);
  const taken: number[] = [];
  for (const { id, y } of visible.sort((a, b) => a.y - b.y)) {
    const free = SLOTS.filter((s) => {
      const top = topOf(y, s);
      return top >= 0 && top + LABEL_PX <= view.height && taken.every((t) => Math.abs(t - top) >= LABEL_PX);
    });
    const crossesLine = (s: LabelSlot) => visible.some((l) => l.y > topOf(y, s) && l.y < topOf(y, s) + LABEL_PX);
    const slot = free.find((s) => !crossesLine(s)) ?? free[0] ?? DEFAULT_SLOT;
    slots.set(id, slot);
    taken.push(topOf(y, slot));
  }
  return slots;
}

/** Vela has no label offset, so blank lines push the text away from its line. */
export const slotText = (label: string, { side, lift }: LabelSlot) => (side === "above" ? label + "\n".repeat(lift) : "\n".repeat(lift) + label);

type Views = { view: PriceView | null; listeners: Set<() => void> };
const views = new WeakMap<Vela, Views>();

/** The price pane's current scale per chart: ChartPane publishes it, useChartLines lays labels out on it. */
export function priceViews(chart: Vela): Views {
  let v = views.get(chart);
  if (!v) views.set(chart, (v = { view: null, listeners: new Set() }));
  return v;
}

export function publishPriceView(chart: Vela, view: PriceView) {
  const v = priceViews(chart);
  v.view = view;
  v.listeners.forEach((notify) => notify());
}
