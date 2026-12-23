/** Elements a toast must not cover: an open dialog, else (nothing behind one can be used) the positions tables and the ticket's button. */
export function keepClear(root: Pick<ParentNode, "querySelectorAll">): Element[] {
  const dialogs = root.querySelectorAll('[data-slot="dialog-content"]');
  return [...(dialogs.length > 0 ? dialogs : root.querySelectorAll("[data-keep-clear]"))];
}

type Box = { left: number; top: number; right: number; bottom: number };
export type ToastPlace = "top-center" | "top-left" | "top-right" | "bottom-left" | "bottom-center" | "bottom-right";

/** sonner's own width and margins; the height fits a long message. */
const WIDTH = 356;
const HEIGHT = 130;
const MARGIN = 24;
const TOP = 56;
const PLACES: ToastPlace[] = ["top-center", "top-left", "top-right", "bottom-left", "bottom-center", "bottom-right"];

function boxAt(place: ToastPlace, window: { width: number; height: number }): Box {
  const [edge, side] = place.split("-");
  const left = side === "left" ? MARGIN : side === "right" ? window.width - MARGIN - WIDTH : (window.width - WIDTH) / 2;
  const top = edge === "top" ? TOP : window.height - MARGIN - HEIGHT;
  return { left, top, right: left + WIDTH, bottom: top + HEIGHT };
}

const overlap = (a: Box, b: Box) => Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left)) * Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));

/** The first place that covers none of them, else the one that covers least. */
export function toastPlace(window: { width: number; height: number }, keepClear: Box[]): ToastPlace {
  const covered = PLACES.map((place) => keepClear.reduce((sum, box) => sum + overlap(boxAt(place, window), box), 0));
  return PLACES[covered.indexOf(Math.min(...covered))];
}
