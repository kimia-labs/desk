import { useState } from "react";
import { motion } from "motion/react";
import { IconFingerprint } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { createBlankBoard } from "@/board/defaultBoard";
import { seedFirstBoard } from "@/board/presets";
import { isDesktopSource, source } from "@/data/source";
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
  const touchIdOn = useAccount((s) => s.wallet.touchId);
  const [isPhrasePending, setIsPhrasePending] = useState(false);
  const [isLeaveWarned, setIsLeaveWarned] = useState(false);
  // Rust signer prompts for Touch ID / password itself; nothing to enable, just say so
  const rust = isDesktopSource(source);
  const finish = () => useSettings.getState().set({ onboarded: true });
  const leave = () => {
    if (isPhrasePending && !isLeaveWarned) return setIsLeaveWarned(true);
    finish();
  };
  const trackPhrase = (pending: boolean) => {
    setIsPhrasePending(pending);
    if (!pending) setIsLeaveWarned(false);
  };

  const pickBoard = (kind: "default" | "blank") => {
    if (kind === "blank") useBoards.getState().addBoard(createBlankBoard("My board"));
    else seedFirstBoard();
    finish();
  };

  // Touch ID was chosen with the wallet password; this step only explains it
  const enableTouchId = () => setStep(2);

  return (
    <Dialog open={!onboarded} onOpenChange={(o) => !o && leave()}>
      {/* fixed top: a centred dialog would move the Create / Import / Watch-only buttons with each form's height */}
      <DialogContent
        className="top-[max(1.5rem,calc(50vh-19rem))] max-h-[calc(100vh-3rem)] translate-y-0 overflow-y-auto sm:max-w-md"
        onInteractOutside={(e) => e.preventDefault()}
        onOpenAutoFocus={(e) => {
          // the dialog itself, not its first button
          e.preventDefault();
          (e.currentTarget as HTMLElement).focus();
        }}
      >
        <DialogHeader>
          <p className="tabular-nums text-[11px] text-muted-foreground">
            Step {step + 1} of {STEPS.length} · {STEPS[step]}
          </p>
          <DialogTitle className="text-[28px] font-medium tracking-[-0.025em]">
            {step === 0 && "Welcome to Desk"}
            {step === 1 && "Enable Touch ID"}
            {step === 2 && "Pick your board"}
          </DialogTitle>
          <DialogDescription>
            {step === 0 && (saved
              ? "Reconnect your saved wallet, import one, or watch a public key."
              : "Create or import a wallet, or watch a public key.")}
            {step === 1 && (rust
              ? touchIdOn
                ? "Touch ID is on: macOS asks for it whenever Desk signs. You choose how often in Settings."
                : "Desk asks for your wallet password to unlock and sign. You can turn on Touch ID in Settings."
              : "Touch ID unlocks your key to sign trades. You choose how often in Settings.")}
            {step === 2 && "Start from the default trading board or an empty one."}
          </DialogDescription>
        </DialogHeader>

        <motion.div key={step} initial={{ opacity: 0, x: 12 }} animate={{ opacity: 1, x: 0 }} transition={{ duration: 0.2 }}>
        {step === 0 && <WalletSetup onDone={() => setStep(1)} onPhrasePending={trackPhrase} />}
        {step === 1 && (
          <div className="flex flex-col items-center gap-4 py-2">
            <IconFingerprint className="h-14 w-14 text-up" aria-hidden />
            <Button size="cta" onClick={rust ? () => setStep(2) : enableTouchId}>{rust ? "Continue" : "Enable Touch ID"}</Button>
          </div>
        )}
        {step === 2 && (
          <div className="grid grid-cols-2 gap-2">
            <Button onClick={() => pickBoard("default")}>Default board</Button>
            <Button variant="secondary" onClick={() => pickBoard("blank")}>Empty board</Button>
          </div>
        )}
        </motion.div>

        {isLeaveWarned && (
          <p role="alert" className="text-[12px] text-warn">
            You haven't confirmed your recovery phrase. You can view it later via Export.
          </p>
        )}
        <div className="flex justify-between pt-2">
          <Button variant="ghost" size="sm" disabled={step === 0} onClick={() => setStep(step - 1)}>Back</Button>
          <Button variant="ghost" size="sm" onClick={leave}>{isLeaveWarned ? "Skip anyway" : "Skip for now"}</Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
