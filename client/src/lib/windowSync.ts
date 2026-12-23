import { source } from "@/data/source";
import { followOtherWindows } from "@/lib/persist";
import { onSaid, say, WIDGET_ID, type Message } from "@/lib/windows";
import { setWallet, useAccount } from "@/store/account";
import { useAlerts } from "@/store/alerts";
import { useBoards } from "@/store/boards";
import { useCli } from "@/store/cli";
import { useJournal } from "@/store/journal";
import { useSession } from "@/store/session";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";

// Each window has its own stores. What is saved (boards, link markets, settings, alerts, journal) follows
// the other windows through the store file; the wallet, the lock and ticket prefills travel as messages.
// Rust checks wallet, lock and limits again on every order, whichever window sends it.

/** A prefill can place an order (hotkey, Click mode): one that comes late, from a window that hung, must not. */
export const RELAY_MAX_AGE_MS = 2_000;

export const isFresh = (nonce: number, now: number) => Math.abs(now - nonce) <= RELAY_MAX_AGE_MS;

/** The last ticket intent heard from another window: not to be sent back. */
let heardIntent = 0;

export async function hear(m: Message) {
  switch (m.kind) {
    case "intent":
      if (!isFresh(m.intent.nonce, Date.now())) return;
      heardIntent = m.intent.nonce;
      return useUi.setState({ ticketIntent: m.intent });
    case "wallet": {
      const wallet = await source?.walletStatus().catch(() => null);
      if (wallet) setWallet(wallet);
      return;
    }
    case "session":
      useSession.setState({ mode: m.mode });
      return source ? useSession.getState().refresh() : undefined;
    case "portfolio":
      if (!WIDGET_ID) useUi.getState().set({ view: "portfolio" });
  }
}

/** Another data source needs a fresh start; the window it was picked in restarts by itself. */
function reloadOnNewSource() {
  const picked = () => JSON.stringify([useSettings.getState().dataSource, useSettings.getState().serverUrl]);
  let current = useSettings.persist.hasHydrated() ? picked() : null;
  return useSettings.persist.onFinishHydration(() => {
    if (current !== null && current !== picked()) location.reload();
    current = picked();
  });
}

/** Keeps this window in step with the others. Returns stop. */
export function startWindowSync(): () => void {
  const offs = [
    followOtherWindows([useSettings, useBoards, useAlerts, useJournal, useCli]),
    onSaid((m) => void hear(m)),
    reloadOnNewSource(),
    useUi.subscribe((s, prev) => {
      const intent = s.ticketIntent;
      if (intent && intent !== prev.ticketIntent && intent.nonce !== heardIntent) say({ kind: "intent", intent });
      if (WIDGET_ID && s.view === "portfolio") {
        s.set({ view: "board" });
        say({ kind: "portfolio" });
      }
    }),
    useAccount.subscribe((s, prev) => {
      if (prev.walletLoaded && (s.wallet.pubkey !== prev.wallet.pubkey || s.wallet.kind !== prev.wallet.kind)) say({ kind: "wallet" });
    }),
    useSession.subscribe((s, prev) => {
      if (s.isUnlocked !== prev.isUnlocked || JSON.stringify(s.mode) !== JSON.stringify(prev.mode)) say({ kind: "session", mode: s.mode });
    }),
  ];
  return () => offs.forEach((off) => off());
}
