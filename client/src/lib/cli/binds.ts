import { HOTKEY_ACTIONS, HOTKEY_LABEL, actionForCombo, bindingProblem, formatCombo, type Hotkeys } from "@/lib/hotkeys";
import type { BindScope, CliBinds } from "@/store/cli";

/** Why `combo` can't be bound in this scope, or null. Trading hotkeys and existing binds win. */
export function bindProblem(combo: string, p: { hotkeys: Hotkeys; binds: CliBinds; scope: BindScope; symbol: string }): string | null {
  const trading = actionForCombo(p.hotkeys, combo);
  if (trading) return `${formatCombo(combo)} is already ${HOTKEY_LABEL[trading]}`;
  // combo is free among trading hotkeys, so the action argument only matters for its modifier rules
  const modifierProblem = bindingProblem(p.hotkeys, HOTKEY_ACTIONS[0], combo);
  if (modifierProblem) return modifierProblem;
  const symbolBinds = p.scope === "global" ? Object.values(p.binds.symbol).flat() : (p.binds.symbol[p.symbol] ?? []);
  return [...p.binds.global, ...symbolBinds].some((b) => b.combo === combo) ? `${formatCombo(combo)} is already bound` : null;
}

/** Command bound to `combo`: the current symbol's binds first, then global. */
export function commandForCombo(binds: CliBinds, combo: string, symbol: string | undefined): string | undefined {
  const symbolBinds = symbol ? (binds.symbol[symbol] ?? []) : [];
  return [...symbolBinds, ...binds.global].find((b) => b.combo === combo)?.command;
}
