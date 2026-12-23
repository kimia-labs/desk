import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { confirmSaved } from "@/overlays/settings/walletActions";

/** After an export: the key is on the clipboard, never in this page. */
export function SecretDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const saved = () => {
    void confirmSaved();
    onClose();
  };
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Secret key copied</DialogTitle>
          <DialogDescription>
            Paste it into your password manager now: Desk clears it from the clipboard after one minute, or when you quit. Missed it? Export again.
          </DialogDescription>
        </DialogHeader>
        <p className="text-[12px] text-warn">Anyone with this key controls the wallet. Never share it or paste it into a website.</p>
        <DialogFooter>
          <Button variant="secondary" onClick={onClose}>Not saved yet</Button>
          <Button onClick={saved}>I saved it</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
