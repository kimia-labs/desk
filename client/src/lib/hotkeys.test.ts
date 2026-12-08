import { expect, test } from "bun:test";
import { DEFAULT_HOTKEYS, actionForCombo, bindingProblem, formatCombo, keyCombo } from "./hotkeys";

const press = (code: string, mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {}) => ({
  code,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

test("keyCombo: code-based keys, fixed modifier order", () => {
  expect(keyCombo(press("Digit1", { shiftKey: true }))).toBe("Shift+1");
  expect(keyCombo(press("Digit2", { altKey: true }))).toBe("Alt+2");
  expect(keyCombo(press("KeyC", { shiftKey: true, ctrlKey: true }))).toBe("Ctrl+Shift+C");
  expect(keyCombo(press("F5"))).toBe("F5");
  expect(keyCombo(press("KeyK", { metaKey: true, shiftKey: true }))).toBe("Shift+Meta+K");
});

test("keyCombo: lone modifier is no combo", () => {
  expect(keyCombo(press("ShiftLeft", { shiftKey: true }))).toBeNull();
  expect(keyCombo(press("AltRight", { altKey: true }))).toBeNull();
  expect(keyCombo(press("MetaLeft", { metaKey: true }))).toBeNull();
});

test("formatCombo: mac symbols", () => {
  expect(formatCombo("Shift+1")).toBe("⇧1");
  expect(formatCombo("Ctrl+Alt+Shift+C")).toBe("⌃⌥⇧C");
});

test("actionForCombo: finds the bound action", () => {
  expect(actionForCombo(DEFAULT_HOTKEYS, "Alt+2")).toBe("sellPreset2");
  expect(actionForCombo(DEFAULT_HOTKEYS, "Shift+9")).toBeUndefined();
  expect(actionForCombo(DEFAULT_HOTKEYS, null)).toBeUndefined();
});

test("defaults: every action has its own combo", () => {
  const combos = Object.values(DEFAULT_HOTKEYS);
  expect(new Set(combos).size).toBe(combos.length);
});

test("bindingProblem: rejects ⌘, bare keys and conflicts", () => {
  expect(bindingProblem(DEFAULT_HOTKEYS, "closeFocused", "Shift+Meta+C")).toContain("reserved");
  expect(bindingProblem(DEFAULT_HOTKEYS, "closeFocused", "C")).toContain("stray key");
  expect(bindingProblem(DEFAULT_HOTKEYS, "closeFocused", "Shift+1")).toContain("Buy size preset 1");
  expect(bindingProblem(DEFAULT_HOTKEYS, "closeFocused", "Shift+C")).toBeNull();
  expect(bindingProblem(DEFAULT_HOTKEYS, "closeFocused", "Ctrl+Shift+C")).toBeNull();
});
