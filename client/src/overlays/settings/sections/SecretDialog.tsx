import { useState } from "react";
import { toast } from "sonner";
import { IconCopy } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { cn } from "@/lib/utils";

/** Secret shown once after export: masked until revealed, copy on request. */
export function SecretDialog({ secret, onClose }: { secret: string | null; onClose: () => void }) {
  const [isShown, setShown] = useState(false);
  const close = () => {
    setShown(false);
    onClose();
  };
  const copy = async () => {
    if (!secret) return;
    await navigator.clipboard.writeText(secret);
    toast.success("Secret key copied. Clear your clipboard after saving it.");
  };
  return (
    <Dialog open={secret !== null} onOpenChange={(o) => !o && close()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Secret key</DialogTitle>
          <DialogDescription>Anyone with this key controls the wallet. Never share it or paste it into a website.</DialogDescription>
        </DialogHeader>
        <p
          aria-label={isShown ? "Secret key" : "Secret key, hidden"}
          className={cn("rounded-control bg-background/60 p-3 font-mono text-[12px] break-all", !isShown && "blur-sm select-none")}
        >
          {secret}
        </p>
        <DialogFooter>
          <Button variant="secondary" onClick={() => setShown((s) => !s)}>{isShown ? "Hide" : "Reveal"}</Button>
          <Button variant="secondary" onClick={copy}>
            <IconCopy aria-hidden /> Copy
          </Button>
          <Button onClick={close}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
