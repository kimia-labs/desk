import { isDesktopSource, source } from "@/data/source";
import { useSession } from "@/store/session";
import { useUi } from "@/store/ui";

/**
 * Gate before signing. Resolves true when the action may go ahead.
 * - Trades in session mode: one Touch ID unlocks the session, later trades pass straight through.
 * - Trades in every-trade mode, and `always` actions (withdraw, approve, export): Touch ID each time.
 * The desktop signer shows the real Touch ID itself for per-action prompts, so only the browser
 * mock shows TouchIdDialog for those.
 */
export function authorize(reason: string, { always = false } = {}): Promise<boolean> {
  const isSessionTrade = !always && useSession.getState().mode.mode === "session";
  if (isSessionTrade) return useSession.getState().ensureUnlocked();
  if (isDesktopSource(source)) return Promise.resolve(true);
  return mockTouchId(reason);
}

function mockTouchId(reason: string): Promise<boolean> {
  return new Promise((resolve) => {
    useUi.getState().set({
      touchIdRequest: {
        reason,
        resolve: (ok) => {
          useUi.getState().set({ touchIdRequest: null });
          resolve(ok);
        },
      },
    });
  });
}
