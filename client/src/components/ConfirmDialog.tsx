import { useRef } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description: string;
  confirmLabel: string;
  onConfirm: () => void;
  /** Focus the confirm so Enter confirms (panic actions). Off by default: irreversible removals keep focus away. */
  focusConfirm?: boolean;
};

/** Destructive confirm. window.confirm isn't reliable in Tauri's WKWebView. */
export function ConfirmDialog({ open, onOpenChange, title, description, confirmLabel, onConfirm, focusConfirm = false }: Props) {
  const confirmRef = useRef<HTMLButtonElement>(null);
  const focusOnConfirm = (e: Event) => {
    if (!focusConfirm) return;
    e.preventDefault();
    confirmRef.current?.focus();
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-sm" onOpenAutoFocus={focusOnConfirm}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button
            ref={confirmRef}
            variant="destructive"
            onClick={() => {
              onConfirm();
              onOpenChange(false);
            }}
          >
            {confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
