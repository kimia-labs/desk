import { source } from "@/data/source";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";

/**
 * Mock Touch ID gate (Wallet & Signing.md, Option A). Resolves true when approved.
 * Honours the Security setting: per trade, or an unlock window of N minutes.
 * The TouchIdDialog overlay renders the request and fakes the sensor delay.
 */
export function authorize(reason: string): Promise<boolean> {
  // Rust signer runs the real Touch ID prompt itself; a mock one here would ask twice
  if (source?.kind === "rust") return Promise.resolve(true);
  const { touchId } = useSettings.getState();
  const ui = useUi.getState();
  if (touchId !== "every" && Date.now() < ui.unlockedUntil) return Promise.resolve(true);

  return new Promise((resolve) => {
    ui.set({
      touchIdRequest: {
        reason,
        resolve: (ok) => {
          const unlockedUntil = ok && touchId !== "every" ? Date.now() + Number(touchId) * 60_000 : 0;
          useUi.getState().set({ touchIdRequest: null, unlockedUntil });
          resolve(ok);
        },
      },
    });
  });
}
