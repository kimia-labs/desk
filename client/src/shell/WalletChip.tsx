import { shortKey } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useAccount } from "@/store/account";
import { useUi } from "@/store/ui";
import { NAV_CHIP } from "@/shell/navClasses";

const openSettings = () => useUi.getState().set({ settingsOpen: true });

export function WalletChip() {
  const pubkey = useAccount((s) => (s.wallet.kind === "none" ? undefined : s.wallet.pubkey));
  const isWatchOnly = useAccount((s) => s.wallet.kind === "watch_only");

  if (!pubkey) {
    return (
      <button type="button" onClick={openSettings} className={NAV_CHIP}>
        Connect wallet
      </button>
    );
  }

  return (
    <button
      type="button"
      onClick={openSettings}
      aria-label={`Wallet ${pubkey}${isWatchOnly ? " (watch only)" : ""}`}
      className={cn(NAV_CHIP, "font-mono")}
    >
      <span className={cn("h-2 w-2 rounded-full", isWatchOnly ? "bg-warn" : "bg-pos")} aria-hidden />
      {shortKey(pubkey)}
    </button>
  );
}
