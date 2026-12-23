import type { DataSourceKind } from "@/data/source";

/** The Mac app moves real money; a plain browser (vite dev) is only a preview. */
export const IS_APP = "__TAURI_INTERNALS__" in window;

/** Demo prices and balances shown inside the real app: only when the user picked them in Settings. */
export const isDemo = (kind: DataSourceKind, isApp = IS_APP) => isApp && kind === "mock";

/**
 * Starts the chosen data source. In the app a failure is thrown, never replaced: made-up prices and
 * balances must not stand in for real ones. The browser preview falls back to the mock.
 */
export async function startChosen<T>(kind: DataSourceKind, start: (kind: DataSourceKind) => Promise<T>, isApp = IS_APP): Promise<T> {
  try {
    return await start(kind);
  } catch (e) {
    if (isApp || kind === "mock") throw e;
    return start("mock");
  }
}
