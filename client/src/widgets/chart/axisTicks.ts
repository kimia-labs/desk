import type { PriceAxisTickContext, PriceAxisTicksFn } from "@luxalgo/vela";

/** Extra px beyond one label height: half the last-price tag + half a tick label. */
const TAG_CLEARANCE_PAD_PX = 6;

/** Price-pane ticks minus any whose label would sit under the last-price tag at `price`. `onView` hears the pane's scale, whenever Vela rebuilds the axis. */
export function ticksClearOf(price: number, onView?: (view: PriceAxisTickContext) => void): PriceAxisTicksFn {
  return (ctx: PriceAxisTickContext) => {
    if (ctx.pane.kind !== "price") return null;
    onView?.(ctx);
    const tagY = ctx.priceToY(price);
    const clearance = ctx.fontSize + TAG_CLEARANCE_PAD_PX;
    return ctx.defaults.filter((tick) => Math.abs(ctx.priceToY(tick.price) - tagY) >= clearance);
  };
}
