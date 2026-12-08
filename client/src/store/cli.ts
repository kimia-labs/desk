import { create } from "zustand";
import { persist } from "zustand/middleware";
import { persistStorage } from "@/lib/persist";

// CLI state: key binds (Hotkeys popover), @variables and aliases (set from the CLI), input history.

export type CliBind = { combo: string; command: string };
export type BindScope = "global" | "symbol";
/** global: always active. symbol: keyed by coin ("SOL"), active only while that market is current. */
export type CliBinds = { global: CliBind[]; symbol: Record<string, CliBind[]> };

const HISTORY_LIMIT = 100;

type CliStore = {
  binds: CliBinds;
  variables: Record<string, string>;
  aliases: Record<string, string>;
  /** oldest first */
  history: string[];
  addBind: (scope: BindScope, symbol: string, bind: CliBind) => void;
  removeBind: (scope: BindScope, symbol: string, combo: string) => void;
  setVariable: (name: string, value: string) => void;
  removeVariable: (name: string) => void;
  setAlias: (name: string, body: string) => void;
  removeAlias: (name: string) => void;
  pushHistory: (line: string) => void;
};

const without = <T>(record: Record<string, T>, key: string) => Object.fromEntries(Object.entries(record).filter(([k]) => k !== key));

function updateScope(binds: CliBinds, scope: BindScope, symbol: string, update: (list: CliBind[]) => CliBind[]): CliBinds {
  if (scope === "global") return { ...binds, global: update(binds.global) };
  return { ...binds, symbol: { ...binds.symbol, [symbol]: update(binds.symbol[symbol] ?? []) } };
}

export const useCli = create<CliStore>()(
  persist(
    (set) => ({
      binds: { global: [], symbol: {} },
      variables: {},
      aliases: {},
      history: [],
      addBind: (scope, symbol, bind) => set((s) => ({ binds: updateScope(s.binds, scope, symbol, (list) => [...list, bind]) })),
      removeBind: (scope, symbol, combo) =>
        set((s) => ({ binds: updateScope(s.binds, scope, symbol, (list) => list.filter((b) => b.combo !== combo)) })),
      setVariable: (name, value) => set((s) => ({ variables: { ...s.variables, [name]: value } })),
      removeVariable: (name) => set((s) => ({ variables: without(s.variables, name) })),
      setAlias: (name, body) => set((s) => ({ aliases: { ...s.aliases, [name]: body } })),
      removeAlias: (name) => set((s) => ({ aliases: without(s.aliases, name) })),
      pushHistory: (line) =>
        set((s) => (s.history.at(-1) === line ? s : { history: [...s.history, line].slice(-HISTORY_LIMIT) })),
    }),
    { name: "cli", storage: persistStorage },
  ),
);
