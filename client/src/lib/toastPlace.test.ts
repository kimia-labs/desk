import { expect, test } from "bun:test";
import { keepClear, toastPlace } from "./toastPlace";

const screen = { width: 1440, height: 900 };
const box = (left: number, top: number, width: number, height: number) => ({ left, top, right: left + width, bottom: top + height });

test("toasts keep off the positions table and the ticket button, wherever the board has them", () => {
  const button = box(1100, 780, 330, 110);
  expect(toastPlace(screen, [box(10, 550, 1080, 340), button])).toBe("top-center");
  // the table across the top: the free corner is at the bottom
  expect(toastPlace(screen, [box(10, 50, 1420, 400), button])).toBe("bottom-left");
  // everything taken: the least covered
  expect(toastPlace(screen, [box(0, 0, 1440, 800)])).toMatch(/^bottom/);
});

test("with a dialog open, toasts keep off the dialog and not what is behind it", () => {
  const page = (dialogs: string[]) => ({ querySelectorAll: (q: string) => (q.includes("dialog") ? dialogs : ["table"]) }) as unknown as ParentNode;
  expect(keepClear(page([])).map(String)).toEqual(["table"]);
  expect(keepClear(page(["dialog"])).map(String)).toEqual(["dialog"]);
  expect(toastPlace(screen, [box(490, 60, 460, 500)])).not.toBe("top-center");
});
