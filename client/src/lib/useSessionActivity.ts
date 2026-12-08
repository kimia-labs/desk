import { useEffect } from "react";
import { source } from "@/data/source";
import { useSession } from "@/store/session";

/** At most one activity ping per window; the signer's idle clock only needs minute precision. */
const ACTIVITY_THROTTLE_MS = 30_000;
const ACTIVITY_EVENTS = ["pointerdown", "pointermove", "keydown", "wheel"] as const;

/** Keeps an unlocked trading session alive while the user is interacting with the window. */
export function useSessionActivity() {
  useEffect(() => {
    let lastPing = 0;
    const onActivity = () => {
      const session = useSession.getState();
      if (!session.isUnlocked || Date.now() - lastPing < ACTIVITY_THROTTLE_MS) return;
      lastPing = Date.now();
      source.sessionActivity().then(session.refresh, () => {});
    };
    for (const type of ACTIVITY_EVENTS) window.addEventListener(type, onActivity, { passive: true });
    return () => {
      for (const type of ACTIVITY_EVENTS) window.removeEventListener(type, onActivity);
    };
  }, []);
}
