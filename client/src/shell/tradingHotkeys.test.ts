import { beforeEach, expect, test } from "bun:test";
import { toast } from "sonner";

// Just enough DOM for the hotkey guard, plus the storage the persisted stores read at import.
class Field {
  tagName = "INPUT";
  isContentEditable = false;
  constructor(public inputMode: string) {}
  closest = () => null;
}
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  HTMLElement: Field,
  HTMLInputElement: Field,
  document: { querySelector: () => null },
  requestAnimationFrame: (f: () => void) => setTimeout(f, 0),
  cancelAnimationFrame: clearTimeout,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { handleTradingHotkey } = await import("./tradingHotkeys");

const press = (target: Field) => {
  let isHandled = false;
  handleTradingHotkey({ repeat: false, code: "Digit1", shiftKey: true, ctrlKey: false, altKey: false, metaKey: false, target, preventDefault: () => (isHandled = true) } as never);
  return isHandled;
};
const toasts = () => toast.getToasts().flatMap((t) => ("title" in t ? [t.title] : []));
beforeEach(() => void toast.dismiss());

test("a hotkey in a number field doesn't trade and says why, once", () => {
  expect([press(new Field("decimal")), press(new Field("decimal"))]).toEqual([false, false]);
  expect(toasts()).toEqual(["Hotkeys are off while you type. Click outside the field first."]);
});

test("in a text field it's just a letter: no trade, no message", () => {
  expect(press(new Field("text"))).toBe(false);
  expect(toasts()).toEqual([]);
});
