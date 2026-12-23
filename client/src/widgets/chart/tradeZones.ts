import type { Vela } from "@luxalgo/vela";
import { registerNativeIndicator, registerRendererLayer, type NativeIndicatorContext } from "@luxalgo/vela/plugin";
import type { InputValue } from "@luxalgo/vela";
import { useEffect, useRef } from "react";
import { formatSignedUsd } from "@/lib/format";
import { NEG, POS, UP } from "./colors";
import type { OrderLine } from "./orderLines";

// Trade zones view: profit and loss areas for open positions plus a trend ribbon. Painted on a layer
// of its own, never as drawings, so it can't be selected, saved or get in the way of clicks.

const TYPE = "desk.trade-zones";
const LEVELS = "levels";
const FAST = 12;
const SLOW = 36;
/** Positions carry no open time, so zones cover the newest bars. */
const ZONE_BARS = 40;
const ZONE_ALPHA = 0.12;
const RIBBON_ALPHA = 0.28;

export type Zone = { entry: number; takeProfit?: number; stopLoss?: number; isLong: boolean };

/** Profit (or loss) in USD if the position closes at `price`, before fees. */
export const pnlAt = (p: { entry: number; size: number; side: string }, price: number) => (price - p.entry) * p.size * (p.side === "short" ? -1 : 1);

export function withPnl(lines: OrderLine[]): OrderLine[] {
  return lines.map((l) => (l.action?.kind === "tpsl" ? { ...l, label: `${l.label}  ${formatSignedUsd(pnlAt(l.action.position, l.price))}` } : l));
}

/** One zone per position with a TP or SL, at the prices the lines show. */
export function zonesOf(lines: OrderLine[]): Zone[] {
  const zones = new Map<string, Zone>();
  for (const { action, price } of lines) {
    if (action?.kind !== "tpsl") continue;
    const p = action.position;
    const key = `${p.venue}:${p.side}`;
    zones.set(key, { ...(zones.get(key) ?? { entry: p.entry, isLong: p.side !== "short" }), [action.leg]: price });
  }
  return [...zones.values()];
}

/** Reward per 1 of risk; null unless the target is in profit and the stop in loss. */
export function rewardPerRisk({ entry, takeProfit, stopLoss, isLong }: Zone): number | null {
  if (takeProfit === undefined || stopLoss === undefined) return null;
  const direction = isLong ? 1 : -1;
  const reward = (takeProfit - entry) * direction;
  const risk = (entry - stopLoss) * direction;
  return reward > 0 && risk > 0 ? reward / risk : null;
}

export function ema(values: number[], length: number): number[] {
  let last = values[0];
  return values.map((v) => (last += (2 / (length + 1)) * (v - last)));
}

registerRendererLayer({
  id: TYPE,
  placement: "below-data",
  create: () => {
    let canvas: HTMLCanvasElement | null = null;
    return {
      mount: (c) => {
        canvas = c;
      },
      render: ({ bars, data, coords, scale, bounds }) => {
        const g = canvas?.getContext("2d");
        if (!canvas || !g) return;
        g.setTransform(1, 0, 0, 1, 0, 0);
        g.clearRect(0, 0, canvas.width, canvas.height);
        // no payload = switched off
        if (data === undefined || data === null || bars.length === 0) return;
        g.setTransform(coords.dpr, 0, 0, coords.dpr, 0, 0);
        g.save();
        g.beginPath();
        g.rect(0, bounds.top, coords.width, bounds.height);
        g.clip();
        const y = (price: number) => coords.priceToY(price, scale, bounds);

        const closes = bars.map((b) => b.close);
        const [fast, slow] = [ema(closes, FAST), ema(closes, SLOW)];
        const view = coords.visibleLogicalRange();
        g.globalAlpha = RIBBON_ALPHA;
        for (let i = Math.max(1, Math.floor(view.from)); i <= Math.min(bars.length - 1, Math.ceil(view.to)); i++) {
          const [left, right] = [coords.logicalToX(i - 1), coords.logicalToX(i)];
          g.fillStyle = fast[i] >= slow[i] ? POS : NEG;
          g.beginPath();
          g.moveTo(left, y(fast[i - 1]));
          g.lineTo(right, y(fast[i]));
          g.lineTo(right, y(slow[i]));
          g.lineTo(left, y(slow[i - 1]));
          g.fill();
        }

        const start = coords.logicalToX(Math.max(0, bars.length - ZONE_BARS));
        for (const zone of data as Zone[]) {
          for (const level of [zone.takeProfit, zone.stopLoss]) {
            if (level === undefined) continue;
            const [top, bottom] = [y(zone.entry), y(level)].sort((a, b) => a - b);
            g.globalAlpha = ZONE_ALPHA;
            g.fillStyle = level > zone.entry === zone.isLong ? POS : NEG;
            g.fillRect(start, top, coords.width - start, bottom - top);
          }
          const ratio = rewardPerRisk(zone);
          if (ratio === null) continue;
          g.globalAlpha = 1;
          g.fillStyle = UP;
          g.font = '11px "Figtree Variable", system-ui, sans-serif';
          // below the entry line: its own label sits above
          g.fillText(`Risk 1 : reward ${ratio.toFixed(1)}`, Math.max(start, 0) + 6, y(zone.entry) + 14);
        }
        g.restore();
      },
    };
  },
});

registerNativeIndicator({
  type: TYPE,
  title: "Trade zones",
  paneHint: "price",
  overlay: true,
  legend: false,
  catalog: false,
  inputsSchema: () => [],
  defaultInputs: () => ({ [LEVELS]: "[]" }),
  create: () => {
    let ctx: NativeIndicatorContext | null = null;
    let levels: InputValue = "[]";
    const push = () => ctx?.pushData(JSON.parse(String(levels)));
    return {
      start: (c, inputs) => {
        ctx = c;
        levels = inputs[LEVELS] ?? "[]";
        c.emit({});
        push();
        c.setStatus("idle");
      },
      setInputs: (inputs) => {
        levels = inputs[LEVELS] ?? "[]";
        push();
      },
      onBars: () => {},
      onViewport: () => {},
      suspend: () => ctx?.pushData(null),
      resume: push,
      stop: () => ctx?.pushData(null),
    };
  },
});

export function useTradeZones(chart: Vela | null, on: boolean, lines: OrderLine[]) {
  const levels = JSON.stringify(zonesOf(lines));
  const latest = useRef(levels);
  const handle = useRef<ReturnType<Vela["addNativeIndicator"]> | null>(null);

  useEffect(() => {
    latest.current = levels;
    handle.current?.setInput(LEVELS, levels);
  }, [levels]);

  useEffect(() => {
    if (!chart || !on) return;
    const h = chart.addNativeIndicator(TYPE, { inputs: { [LEVELS]: latest.current } });
    handle.current = h;
    return () => {
      handle.current = null;
      h.remove();
    };
  }, [chart, on]);
}
