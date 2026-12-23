import { ConfirmDialog } from "@/components/ConfirmDialog";
import { switchWallet } from "@/overlays/settings/walletActions";
import { useUi } from "@/store/ui";

/** Algos and live strategies trade with the wallet that started them, so they can't run while another is in use. */
export function SwitchWalletDialog() {
  const to = useUi((s) => s.pauseToSwitch);
  return (
    <ConfirmDialog
      open={to !== null}
      onOpenChange={(open) => !open && useUi.getState().set({ pauseToSwitch: null })}
      title={`Pause trading and use ${to?.name ?? "it"}?`}
      description="Algos or live strategies are running with this wallet. Switching pauses them and pulls their resting orders. Stop-losses already set stay on the venue. They wait here, paused, until you switch back and resume them."
      confirmLabel="Pause and switch"
      onConfirm={() => to && void switchWallet(to, true)}
    />
  );
}
