import { create } from "zustand";
import type { PriorityFee } from "@/gen";
import { source } from "@/data/source";
import { useSettings } from "@/store/settings";

/** Mirrors client/src-tauri/src/spot/jito.rs. */
export const MIN_TIP_LAMPORTS = 1_000;
export const DEFAULT_TIP_LAMPORTS = 100_000;

/** Rust owns the choice and every swap reads it there; undefined = not read yet. */
export const useSwapProtection = create<{ tip: number | null | undefined }>(() => ({ tip: undefined }));

export async function refreshSwapProtection(): Promise<void> {
  useSwapProtection.setState({ tip: await source.spotProtection() });
}

export async function setSwapProtection(tip: number | null): Promise<void> {
  await source.spotProtectionSet(tip);
  useSwapProtection.setState({ tip });
}

/** The most a swap pays on top of the base fee: the tip when protected, else the priority fee cap. */
export const extraLamports = (fee: PriorityFee, tip: number | null | undefined) => tip ?? (fee.level === "off" ? 0 : fee.maxLamports);
export const useExtraLamports = () => extraLamports(useSettings((s) => s.spotFee), useSwapProtection((s) => s.tip));
