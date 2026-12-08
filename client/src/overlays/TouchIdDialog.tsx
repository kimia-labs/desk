import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { useUi } from "@/store/ui";
import { FingerprintScan, type ScanState } from "./touchId/FingerprintScan";

// ponytail: mock sensor delay; real Touch ID via LocalAuthentication bridge in Rust (Wallet & Signing.md)
const SENSOR_MS = 1200;
/** How long the success check stays before the dialog closes, so the confirmation registers. */
const SUCCESS_HOLD_MS = 650;

const STATUS: Record<ScanState, string> = {
  scanning: "Touch the sensor to approve",
  success: "Approved",
  failed: "Not recognised",
};

export function TouchIdDialog() {
  const request = useUi((s) => s.touchIdRequest);
  const [state, setState] = useState<ScanState>("scanning");

  useEffect(() => {
    if (!request) return;
    setState("scanning");
    const read = setTimeout(() => setState("success"), SENSOR_MS);
    const done = setTimeout(() => request.resolve(true), SENSOR_MS + SUCCESS_HOLD_MS);
    return () => {
      clearTimeout(read);
      clearTimeout(done);
    };
  }, [request]);

  return (
    <Dialog open={!!request} onOpenChange={(open) => !open && request?.resolve(false)}>
      <DialogContent showCloseButton={false} className="flex w-72 flex-col items-center gap-4 pt-7 text-center">
        <FingerprintScan state={state} />
        <DialogTitle className="text-[15px]">Touch ID</DialogTitle>
        <DialogDescription className="text-[12px]">{request?.reason}</DialogDescription>
        <p role="status" className="text-[11px] text-muted-foreground">
          {STATUS[state]}
        </p>
        <Button variant="ghost" size="sm" disabled={state === "success"} onClick={() => request?.resolve(false)}>
          Cancel
        </Button>
      </DialogContent>
    </Dialog>
  );
}
