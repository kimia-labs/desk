import { createBlankBoard } from "@/board/defaultBoard";
import type { Board } from "@/store/boards";

// Placeholder for slice #75: each preset lays out its built widgets.

export const PRESETS = ["Token", "Risk", "Discover", "LP"] as const;
export type PresetName = (typeof PRESETS)[number];

export function createPresetBoard(name: PresetName): Board {
  return createBlankBoard(name);
}
