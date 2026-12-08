import { useState } from "react";
import { motion } from "motion/react";
import { IconFingerprint } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { createBlankBoard, createDefaultBoard } from "@/board/defaultBoard";
import { isDesktopSource, source } from "@/data/source";
import { authorize } from "@/lib/touchId";
import { useAccount } from "@/store/account";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { WalletSetup } from "@/overlays/WalletSetup";

const STEPS = ["Wallet", "Touch ID", "Board"] as const;

/** First launch: wallet → Touch ID → default board. Skip = watch-only, no wallet yet. */
export function Onboarding() {
  const onboarded = useSettings((s) => s.onboarded);
  const [step, setStep] = useState(0);
  const saved = useAccount((s) => Boolean(s.wallet.saved));
  // Rust signer always gates the key with Touch ID; nothing to enable, just say so
  const rust = isDesktopSource(source);
  const finish = () => useSettings.getState().set({ onboarded: true });

  const pickBoard = (kind: "default" | "blank") => {
    const { boards, addBoard } = useBoards.getState();
    if (kind === "blank" || boards.length === 0) addBoard(kind === "blank" ? createBlankBoard("My board") : createDefaultBoard());
    finish();
  };

  const enableTouchId = async () => {
    if (await authorize("Enable Touch ID for Desk")) setStep(2);
  };

  return (
    <Dialog open={!onboarded} onOpenChange={(o) => !o && finish()}>
      <DialogContent className="sm:max-w-md" onInteractOutside={(e) => e.preventDefault()}>
        <DialogHeader>
          <p className="font-mono text-[11px] text-muted-foreground">
            Step {step + 1} of {STEPS.length} · {STEPS[step]}
          </p>
          <DialogTitle className="font-serif text-[28px] font-normal">
            {step === 0 && "Welcome to Desk"}
            {step === 1 && "Enable Touch ID"}
            {step === 2 && "Pick your board"}
          </DialogTitle>
          <DialogDescription>
            {step === 0 && (saved
              ? "Reconnect your saved wallet, import one, or watch a public key."
              : "Create or import a wallet, or watch a public key.")}
            {step === 1 && (rust
              ? "Touch ID is on: macOS asks for it whenever Desk signs. You choose how often in Settings."
              : "Touch ID unlocks your key to sign trades. You choose how often in Settings.")}
            {step === 2 && "Start from the default trading board or an empty one."}
          </DialogDescription>
        </DialogHeader>

        <motion.div key={step} initial={{ opacity: 0, x: 12 }} animate={{ opacity: 1, x: 0 }} transition={{ duration: 0.2 }}>
        {step === 0 && <WalletSetup onDone={() => setStep(1)} />}
        {step === 1 && (
          <div className="flex flex-col items-center gap-4 py-2">
            <IconFingerprint className="h-14 w-14 text-up" aria-hidden />
            <Button className="w-full" onClick={rust ? () => setStep(2) : enableTouchId}>{rust ? "Continue" : "Enable Touch ID"}</Button>
          </div>
        )}
        {step === 2 && (
          <div className="grid grid-cols-2 gap-2">
            <Button onClick={() => pickBoard("default")}>Default board</Button>
            <Button variant="secondary" onClick={() => pickBoard("blank")}>Empty board</Button>
          </div>
        )}
        </motion.div>

        <div className="flex justify-between pt-2">
          <Button variant="ghost" size="sm" disabled={step === 0} onClick={() => setStep(step - 1)}>Back</Button>
          <Button variant="ghost" size="sm" onClick={finish}>Skip for now</Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
