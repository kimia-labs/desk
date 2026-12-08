import { useEffect, useRef, useState } from "react";
import type { SerializedDrawing, Vela } from "@luxalgo/vela";

/** The user's drawings, per Vela symbol. */
export type SavedDrawings = Record<string, SerializedDrawing[]>;

const DOC_VERSION = 1;
const USER_ID_PREFIX = "user-";

const hostIds = new WeakMap<Vela, Set<string>>();

/**
 * Ids of host-owned drawings (order lines) on a chart. The host adds and deletes its ids here;
 * they are never saved as user drawings and get no quick-settings popup.
 */
export function hostDrawingIds(chart: Vela): Set<string> {
  let ids = hostIds.get(chart);
  if (!ids) hostIds.set(chart, (ids = new Set()));
  return ids;
}

export function userDrawings(all: SerializedDrawing[], host: ReadonlySet<string>): SerializedDrawing[] {
  return all.filter((d) => !host.has(d.id));
}

/** Current host drawings (ids kept, so the host still finds them) plus a symbol's saved drawings
 *  under fresh ids that can't collide with Vela's `dw-N` ids. */
export function restoredDrawings(all: SerializedDrawing[], host: ReadonlySet<string>, saved: SerializedDrawing[]) {
  const kept = all.filter((d) => host.has(d.id));
  return [...kept, ...saved.map((d, i) => ({ ...d, id: `${USER_ID_PREFIX}${i}` }))];
}

const SAVE_EVENTS = ["drawing:created", "drawing:edited", "drawing:removed", "drawing:history"] as const;

/**
 * Keeps one set of user drawings per symbol: saves on every drawing change, swaps the set when
 * the symbol changes, and restores it once the chart is ready. Returns whether a host drawing is
 * selected (its popup must stay hidden).
 */
export function useDrawingPersistence(chart: Vela | null, saved: SavedDrawings, onSave: (next: SavedDrawings) => void) {
  const latest = useRef({ saved, onSave });
  const [hostSelected, setHostSelected] = useState(false);

  useEffect(() => {
    latest.current = { saved, onSave };
  }, [saved, onSave]);

  useEffect(() => {
    if (!chart) return;
    const drawings = chart.drawings;
    const host = hostDrawingIds(chart);
    let symbol = chart.market.symbol ?? "";

    const restore = () => {
      const doc = { version: DOC_VERSION, drawings: restoredDrawings(drawings.all(), host, latest.current.saved[symbol] ?? []) } as const;
      drawings.fromJSON(doc);
    };

    let live = true;
    const save = () => {
      if (!live) return;
      const { saved: current, onSave: write } = latest.current;
      const mine = userDrawings(drawings.all(), host);
      if (JSON.stringify(mine) === JSON.stringify(current[symbol] ?? [])) return;
      write({ ...current, [symbol]: mine });
    };

    const onMarket = ({ symbol: next }: { symbol: string }) => {
      if (next === symbol) return;
      symbol = next;
      restore();
    };

    const onSelected = ({ ids }: { ids: string[] }) => setHostSelected(ids.some((id) => host.has(id)));

    restore();
    const offs = [
      // deferred: `drawing:created` fires inside `drawings.add`, before useChartLines registers a host id
      ...SAVE_EVENTS.map((e) => chart.on(e, () => queueMicrotask(save))),
      chart.on("market:changed", onMarket),
      chart.on("drawing:selected", onSelected),
    ];
    return () => {
      live = false;
      offs.forEach((off) => off());
    };
  }, [chart]);

  return hostSelected;
}
