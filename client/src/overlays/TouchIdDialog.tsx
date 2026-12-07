import { useEffect, useState } from "react";
import { IconFingerprint } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { cn } from "@/lib/utils";
import { useUi } from "@/store/ui";

// ponytail: mock sensor delay; real Touch ID via LocalAuthentication bridge in Rust (Wallet & Signing.md)
const SENSOR_MS = 1200;

export function TouchIdDialog() {
  const request = useUi((s) => s.touchIdRequest);
  const [approved, setApproved] = useState(false);

  useEffect(() => {
    if (!request) return;
    setApproved(false);
    const read = setTimeout(() => setApproved(true), SENSOR_MS);
    const done = setTimeout(() => request.resolve(true), SENSOR_MS + 350);
    return () => {
      clearTimeout(read);
      clearTimeout(done);
    };
  }, [request]);

  return (
    <Dialog open={!!request} onOpenChange={(open) => !open && request?.resolve(false)}>
      <DialogContent showCloseButton={false} className="flex w-72 flex-col items-center gap-4 text-center">
        <IconFingerprint
          aria-hidden
          className={cn("h-14 w-14 transition-colors duration-150", approved ? "text-pos" : "animate-pulse text-up")}
        />
        <DialogTitle className="text-[15px]">Touch ID</DialogTitle>
        <DialogDescription className="text-[12px]">{request?.reason}</DialogDescription>
        <p role="status" className="text-[11px] text-muted-foreground">
          {approved ? "Approved" : "Touch the sensor to approve"}
        </p>
        <Button variant="ghost" size="sm" onClick={() => request?.resolve(false)}>
          Cancel
        </Button>
      </DialogContent>
    </Dialog>
  );
}
