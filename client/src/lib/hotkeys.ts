// Trading hotkey combos: "Ctrl+Alt+Shift+Meta+<key>", key from e.code so ⇧1 / ⌥1 match on every layout.

export const HOTKEY_ACTIONS = [
  "buyPreset1",
  "buyPreset2",
  "buyPreset3",
  "sellPreset1",
  "sellPreset2",
  "sellPreset3",
  "closeFocused",
  "cancelFocusedSymbol",
  "reverseFocused",
  "limitBestBid",
  "limitBestAsk",
  "cancelLast",
  "breakevenStop",
  "close25",
  "close50",
  "close75",
] as const;
export type HotkeyAction = (typeof HOTKEY_ACTIONS)[number];
/** "" = no keys set. */
export type Hotkeys = Record<HotkeyAction, string>;

export const DEFAULT_HOTKEYS: Hotkeys = {
  buyPreset1: "Shift+1",
  buyPreset2: "Shift+2",
  buyPreset3: "Shift+3",
  sellPreset1: "Alt+1",
  sellPreset2: "Alt+2",
  sellPreset3: "Alt+3",
  closeFocused: "Shift+C",
  cancelFocusedSymbol: "Shift+X",
  reverseFocused: "Shift+R",
  limitBestBid: "Alt+B",
  limitBestAsk: "Alt+A",
  cancelLast: "Alt+X",
  breakevenStop: "Alt+E",
  close25: "Alt+Shift+1",
  close50: "Alt+Shift+2",
  close75: "Alt+Shift+3",
};

type KeyPress = Pick<KeyboardEvent, "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

const MODIFIERS = [
  { flag: "ctrlKey", name: "Ctrl", symbol: "⌃" },
  { flag: "altKey", name: "Alt", symbol: "⌥" },
  { flag: "shiftKey", name: "Shift", symbol: "⇧" },
  { flag: "metaKey", name: "Meta", symbol: "⌘" },
] as const;
const MODIFIER_CODE = /^(Shift|Control|Alt|Meta|OS)(Left|Right)?$/;
const TYPING_SAFE_MODIFIERS = ["Ctrl", "Alt", "Shift"];

export const HOTKEY_LABEL: Record<HotkeyAction, string> = {
  buyPreset1: "Buy size preset 1",
  buyPreset2: "Buy size preset 2",
  buyPreset3: "Buy size preset 3",
  sellPreset1: "Sell size preset 1",
  sellPreset2: "Sell size preset 2",
  sellPreset3: "Sell size preset 3",
  closeFocused: "Close focused position",
  cancelFocusedSymbol: "Cancel focused market's orders",
  reverseFocused: "Reverse focused position",
  limitBestBid: "Limit buy at best bid",
  limitBestAsk: "Limit sell at best ask",
  cancelLast: "Cancel last order",
  breakevenStop: "Move stop to breakeven",
  close25: "Close 25%",
  close50: "Close 50%",
  close75: "Close 75%",
};

/** "Digit1" → "1", "KeyC" → "C", anything else keeps its code ("F5", "Comma"). */
function keyName(code: string): string {
  return code.match(/^(?:Digit|Key)(.)$/)?.[1] ?? code;
}

/** Normalized combo, or null for a lone modifier press. */
export function keyCombo(e: KeyPress): string | null {
  if (MODIFIER_CODE.test(e.code)) return null;
  const held = MODIFIERS.filter((m) => e[m.flag]).map((m) => m.name);
  return [...held, keyName(e.code)].join("+");
}

/** "Shift+1" → "⇧1". */
export function formatCombo(combo: string): string {
  const parts = combo.split("+");
  const key = parts.pop() ?? "";
  const symbols = MODIFIERS.filter((m) => parts.includes(m.name)).map((m) => m.symbol);
  return [...symbols, key].join("");
}

export function actionForCombo(hotkeys: Hotkeys, combo: string | null): HotkeyAction | undefined {
  return combo ? HOTKEY_ACTIONS.find((action) => hotkeys[action] === combo) : undefined;
}

/** Why `combo` can't be bound to `action`, or null when it can. */
export function bindingProblem(hotkeys: Hotkeys, action: HotkeyAction, combo: string): string | null {
  const modifiers = combo.split("+").slice(0, -1);
  if (modifiers.includes("Meta")) return "⌘ shortcuts are reserved for the app";
  if (!modifiers.some((m) => TYPING_SAFE_MODIFIERS.includes(m))) return "Add ⇧, ⌥ or ⌃ so a stray key can't trade";
  const taken = actionForCombo(hotkeys, combo);
  return taken && taken !== action ? `${formatCombo(combo)} is already ${HOTKEY_LABEL[taken]}` : null;
}

/** A blocking dialog is open; the non-modal Add Widget drawer and dialogs still fading out don't count. */
export const MODAL_DIALOG = '[role="dialog"]:not([data-widget-drawer], [data-state="closed"]), [role="alertdialog"]:not([data-state="closed"])';
export const isModalOpen = () => document.querySelector(MODAL_DIALOG) !== null;

export const isTyping = (el: EventTarget | null) =>
  el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || (el instanceof HTMLElement && el.isContentEditable);

/** NumericInput: letters and symbols don't type anything there. */
export const isNumberField = (el: EventTarget | null) => el instanceof HTMLInputElement && (el.inputMode === "decimal" || el.inputMode === "numeric");
