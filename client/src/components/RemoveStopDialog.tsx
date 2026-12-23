import { ConfirmDialog } from "@/components/ConfirmDialog";

type Props = { open: boolean; onOpenChange: (open: boolean) => void; market: string; onConfirm: () => void };

/** Asked before a stop-loss goes away, wherever it is removed. */
export function RemoveStopDialog({ market, ...dialog }: Props) {
  return (
    <ConfirmDialog
      {...dialog}
      title="Remove stop-loss?"
      description={`Nothing will close your ${market} position if the price moves against you.`}
      confirmLabel="Remove stop-loss"
    />
  );
}
