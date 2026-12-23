import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";

const DELETE_FOREVER =
  "The secret key is deleted from this Mac forever, with this wallet's venue links and algos. Desk can't bring it back. Unless you export it first (or still have the seed phrase), any funds in this wallet are lost.";
const FORGET_WATCH_ONLY = "Desk forgets this public key. Nothing is stored that could move funds.";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** watch-only wallets have no secret to export */
  canExport: boolean;
  /** its phrase was never confirmed nor its key exported */
  needsBackup: boolean;
  onExport: () => void;
  onRemove: () => void;
};

/** Remove = the key is deleted forever, so the dialog offers Export first. */
export function RemoveWalletDialog({ open, onOpenChange, canExport, needsBackup, onExport, onRemove }: Props) {
  const runAndClose = (action: () => void) => () => {
    onOpenChange(false);
    action();
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{canExport ? "Remove wallet forever?" : "Remove watch-only wallet?"}</DialogTitle>
          <DialogDescription>{canExport ? DELETE_FOREVER : FORGET_WATCH_ONLY}</DialogDescription>
        </DialogHeader>
        {needsBackup && (
          <p role="alert" className="text-[12px] text-warn">
            You haven't confirmed this wallet's recovery phrase or exported its key. This Mac may hold the only copy.
          </p>
        )}
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>Cancel</Button>
          {canExport && <Button variant="secondary" onClick={runAndClose(onExport)}>Export key first</Button>}
          <Button variant="destructive" onClick={runAndClose(onRemove)}>{canExport ? "Delete key forever" : "Remove"}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
