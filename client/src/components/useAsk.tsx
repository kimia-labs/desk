import { useCallback, useRef, useState } from "react";
import { ConfirmDialog } from "@/components/ConfirmDialog";

/** A change waiting for the trader's yes. `onNo` puts back what already shows as changed. */
export type Asked = { title: string; text: string; confirmLabel: string; run: () => void; onNo?: () => void };

/** One "are you sure" dialog: `ask` runs at once without a note. */
export function useAsk() {
  const [asked, setAsked] = useState<Asked | null>(null);
  const [open, setOpen] = useState(false);
  const isYes = useRef(false);
  const ask = useCallback((note: string | null, a: Omit<Asked, "text">) => {
    if (!note) return a.run();
    isYes.current = false;
    setAsked({ ...a, text: note });
    setOpen(true);
  }, []);
  const close = (next: boolean) => {
    setOpen(next);
    if (!next && !isYes.current) asked?.onNo?.();
  };
  const dialog = (
    <ConfirmDialog
      open={open}
      onOpenChange={close}
      title={asked?.title ?? ""}
      description={asked?.text ?? ""}
      confirmLabel={asked?.confirmLabel ?? ""}
      onConfirm={() => {
        isYes.current = true;
        asked?.run();
      }}
    />
  );
  return { ask, dialog };
}
