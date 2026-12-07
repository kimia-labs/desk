import { source } from "@/data/source";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";

/**
 * Mock Touch ID gate (Wallet & Signing.md, Option A). Resolves true when approved.
 * Trades honour the Security mode (every trade, or an unlock window of N minutes);
 * `always` (withdrawals, approvals, claims, key export) asks every time.
 * The TouchIdDialog overlay renders the request and fakes the sensor delay.
 */
export function authorize(reason: string, { always = false } = {}): Promise<boolean> {
  // Rust signer runs the real Touch ID prompt itself; a mock one here would ask twice
  if (source?.kind === "rust") return Promise.resolve(true);
  const { touchId } = useSettings.getState();
  const ui = useUi.getState();
  const windowed = !always && touchId !== "every";
  if (windowed && Date.now() < ui.unlockedUntil) return Promise.resolve(true);

  return new Promise((resolve) => {
    ui.set({
      touchIdRequest: {
        reason,
        resolve: (ok) => {
          const patch = ok && windowed ? { unlockedUntil: Date.now() + Number(touchId) * 60_000 } : {};
          useUi.getState().set({ touchIdRequest: null, ...patch });
          resolve(ok);
        },
      },
    });
  });
}
