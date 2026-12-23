import { useEffect, useRef } from "react";
import type { SerializedDrawing, Vela } from "@luxalgo/vela";
import { hostDrawingIds } from "./drawings";
import { placeLabels, priceViews, slotText, type LabelSlot } from "./labelSlots";

/** `lineStyle` defaults to dashed when draggable, solid when locked. */
export type ChartLine = { id: string; price: number; color: string; label: string; draggable: boolean; lineStyle?: LineStyle };
type LineStyle = "solid" | "dashed" | "dotted";

/** `line` mirrors what the chart shows (a drag moves it before the host answers). */
type Placed = { drawingId: string; line: ChartLine; slot: LabelSlot };

const LINE_WIDTH = 1;

/**
 * Host-owned horizontal lines (orders, TP/SL, entry, liq) on Vela's drawings layer, shared with
 * the user's own drawings; their ids go in `hostDrawingIds` to tell them apart. A drag on a draggable
 * line reports the dropped price via `onMove`; the host accepts by passing the new price back in
 * `lines`, and a line whose price the host keeps snaps back on the next render. Locked lines can't
 * be dragged; ⌘-drag clones are removed and a line the user deletes comes straight back. Undo
 * chords are off so ⌘Z can't rewind host state. A click (press and release, no drag) reports the
 * line via `onClick`.
 */
export function useChartLines(
  chart: Vela | null,
  lines: ChartLine[],
  onMove: (id: string, price: number) => void,
  onClick?: (id: string) => void,
) {
  const placed = useRef(new Map<string, Placed>());
  const latest = useRef({ lines, onMove, onClick });
  const sync = useRef<(() => void) | null>(null);

  useEffect(() => {
    latest.current = { lines, onMove, onClick };
    sync.current?.();
  }, [lines, onMove, onClick]);

  useEffect(() => {
    if (!chart?.drawings.supported) return;
    const drawings = chart.drawings;
    const host = hostDrawingIds(chart);
    const views = priceViews(chart);
    const lineIdOf = (drawingId: string) => [...placed.current].find(([, p]) => p.drawingId === drawingId)?.[0];
    let adding = false;

    const add = (line: ChartLine, slot: LabelSlot) => {
      adding = true;
      const drawing = drawings.add("hline", { anchors: [anchor(line)], ...look(line, slot) });
      adding = false;
      if (!drawing) return;
      host.add(drawing.id);
      placed.current.set(line.id, { drawingId: drawing.id, line, slot });
      drawings.lock(drawing.id, !line.draggable);
    };

    const move = (p: Placed, line: ChartLine, slot: LabelSlot) => {
      // a label-only change keeps the anchor: the line may be mid-drag
      const anchors = p.line.price === line.price ? {} : { anchors: [anchor(line)] };
      p.line = line;
      p.slot = slot;
      drawings.update(p.drawingId, { ...anchors, ...look(line, slot) });
      drawings.lock(p.drawingId, !line.draggable);
    };

    const reconcile = () => {
      const wanted = new Map(latest.current.lines.map((l) => [l.id, l]));
      for (const [lineId, p] of placed.current) {
        if (wanted.has(lineId)) continue;
        placed.current.delete(lineId);
        host.delete(p.drawingId);
        drawings.remove(p.drawingId);
      }
      const slots = placeLabels(latest.current.lines, views.view);
      for (const line of wanted.values()) {
        const slot = slots.get(line.id)!;
        const p = placed.current.get(line.id);
        if (!p) add(line, slot);
        else if (!sameLine(p.line, line) || p.slot.side !== slot.side || p.slot.lift !== slot.lift) move(p, line, slot);
      }
    };

    const onEdited = ({ id }: { id: string }) => {
      const p = placed.current.get(lineIdOf(id) ?? "");
      const price = drawings.all().find((d) => d.id === id)?.anchors[0]?.price;
      if (!p || price === undefined || price === p.line.price) return;
      p.line = { ...p.line, price };
      latest.current.onMove(p.line.id, price);
    };

    const onCreated = ({ id }: { id: string }) => {
      if (adding || lineIdOf(id)) return;
      const drawing = drawings.all().find((d) => d.id === id);
      const labels = [...placed.current.values()].map((p) => p.line.label);
      if (drawing && isLineClone(drawing, labels)) drawings.remove(id);
    };

    const onRemoved = ({ id }: { id: string }) => {
      const lineId = lineIdOf(id);
      if (!lineId) return;
      host.delete(id);
      placed.current.delete(lineId);
      reconcile();
    };

    const onClicked = ({ id }: { id: string }) => {
      const lineId = lineIdOf(id);
      if (lineId) latest.current.onClick?.(lineId);
    };

    // Vela publishes the scale while it paints: touch the drawings on the next frame
    let frame = 0;
    const onView = () => {
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        reconcile();
      });
    };
    views.listeners.add(onView);

    chart.renderer.set("historyChords", false);
    const offs = [
      chart.on("drawing:edited", onEdited),
      chart.on("drawing:created", onCreated),
      chart.on("drawing:removed", onRemoved),
      chart.on("drawing:click", onClicked),
    ];
    sync.current = reconcile;
    reconcile();
    return () => {
      offs.forEach((off) => off());
      views.listeners.delete(onView);
      cancelAnimationFrame(frame);
      sync.current = null;
      drawings.removeMany([...placed.current.values()].map((p) => p.drawingId));
      placed.current.clear();
      host.clear();
    };
  }, [chart]);
}

/** A ⌘-drag copy of an order line: an hline carrying one of the host's labels. */
export function isLineClone(drawing: Pick<SerializedDrawing, "type" | "text">, labels: string[]) {
  return drawing.type === "hline" && labels.includes(drawing.text?.value?.trim() ?? "");
}

function anchor(line: ChartLine) {
  return { time: Date.now(), price: line.price };
}

function look(line: ChartLine, slot: LabelSlot) {
  return {
    style: { lineColor: line.color, lineWidth: LINE_WIDTH, lineStyle: line.lineStyle ?? (line.draggable ? ("dashed" as const) : ("solid" as const)) },
    text: { value: slotText(line.label, slot), side: slot.side, color: line.color, size: "small" as const, hAlign: "right" as const, vAlign: "center" as const, place: "end" as const },
  };
}

function sameLine(a: ChartLine, b: ChartLine) {
  return a.price === b.price && a.color === b.color && a.label === b.label && a.draggable === b.draggable && a.lineStyle === b.lineStyle;
}
