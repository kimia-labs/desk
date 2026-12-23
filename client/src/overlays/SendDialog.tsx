import { useEffect, useState } from "react";
import { IconAlertTriangle, IconExternalLink, IconLoader2 } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { NumericInput } from "@/components/ui/numeric-input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { source, toErrorDto } from "@/data/source";
import type { SendPreview, TokenBalance } from "@/gen";
import { openExternal } from "@/lib/persist";
import { SOL_MINT } from "@/lib/risk/exposure";
import { SOL, askText, inGroups, sendAssets, sendName, stepAfterSend, type SendStep } from "@/lib/send";
import { confirmWith } from "@/lib/sensitive";
import { decimal, fundsError } from "@/lib/trading";
import { explorerUrl } from "@/lib/transfers";
import { canTrade, refreshWalletBalances, refreshWalletTokens, useAccount } from "@/store/account";
import { openPortfolioAt, useUi } from "@/store/ui";

const close = () => useUi.getState().set({ sendOpen: false });

/** Sends SOL or a token to another Solana address. Opened by `openSend`; mounted once in App. */
export function SendDialog() {
  const isOpen = useUi((s) => s.sendOpen);
  const canSign = useAccount((s) => canTrade(s.wallet));
  // remounted per opening: every send starts at an empty form
  return isOpen && canSign ? <SendFlow /> : null;
}

function SendFlow() {
  const [step, setStep] = useState<SendStep>("form");
  const [asset, setAsset] = useState(SOL);
  const [to, setTo] = useState("");
  const [amount, setAmount] = useState("");
  const [preview, setPreview] = useState<SendPreview | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [isChecking, setChecking] = useState(false);
  const [tx, setTx] = useState<string | null>(null);

  const review = async () => {
    setMessage(null);
    setChecking(true);
    try {
      setPreview(await source.sendPrepare(to, asset === SOL ? null : asset, amount));
      setStep("review");
    } catch (e) {
      setMessage(toErrorDto(e).message);
    } finally {
      setChecking(false);
    }
  };

  const send = async (p: SendPreview) => {
    setMessage(null);
    if (!(await confirmWith(askText(p), (password) => source.sendApprove(p.id, password)))) return setMessage("Approval cancelled. Nothing was sent.");
    setStep("sending");
    try {
      setTx(await source.sendFunds(p.id));
      setStep("done");
    } catch (e) {
      const next = stepAfterSend(toErrorDto(e));
      setStep(next.step);
      setMessage(next.message);
    }
    void refreshWalletBalances();
    void refreshWalletTokens();
  };

  const isBusy = step === "sending";
  return (
    <Dialog open onOpenChange={(o) => !o && !isBusy && close()}>
      <DialogContent className="sm:max-w-md" showCloseButton={!isBusy} onInteractOutside={(e) => e.preventDefault()}>
        <DialogHeader>
          <DialogTitle>{step === "form" ? "Send from wallet" : step === "done" ? "Sent" : "Check and send"}</DialogTitle>
          <DialogDescription>{step === "form" ? "To another Solana address. A send can't be undone." : "Compare the address with where you got it from, not with what you pasted: some malware swaps copied addresses."}</DialogDescription>
        </DialogHeader>
        {step === "form" ? (
          <SendForm asset={asset} setAsset={setAsset} to={to} setTo={setTo} amount={amount} setAmount={setAmount} isChecking={isChecking} message={message} onReview={review} />
        ) : (
          preview && <Review preview={preview} message={message} step={step} tx={tx} />
        )}
        {step !== "form" && (
          <DialogFooter>
            {step === "review" && preview && (
              <>
                <Button variant="ghost" onClick={() => setStep("form")}>
                  Back
                </Button>
                <Button onClick={() => void send(preview)}>Send</Button>
              </>
            )}
            {isBusy && (
              <Button disabled>
                <IconLoader2 className="animate-spin" aria-hidden /> Sending…
              </Button>
            )}
            {step === "failed" && (
              <Button variant="ghost" onClick={() => setStep("form")}>
                Back to the form
              </Button>
            )}
            {step === "unknown" && (
              <Button
                variant="ghost"
                onClick={() => {
                  close();
                  openPortfolioAt("transfers");
                }}
              >
                Open transfers
              </Button>
            )}
            {(step === "done" || step === "failed" || step === "unknown") && <Button onClick={close}>Close</Button>}
          </DialogFooter>
        )}
      </DialogContent>
    </Dialog>
  );
}

type FormProps = {
  asset: string;
  setAsset: (v: string) => void;
  to: string;
  setTo: (v: string) => void;
  amount: string;
  setAmount: (v: string) => void;
  isChecking: boolean;
  message: string | null;
  onReview: () => void;
};

function SendForm({ asset, setAsset, to, setTo, amount, setAmount, isChecking, message, onReview }: FormProps) {
  const tokens = useAccount((s) => s.walletTokens);
  const balance = useBalance(asset);
  const name = sendName(asset);
  const reason = fundsError(amount, { asset: name, decimals: balance?.decimals ?? 9, available: balance ? Number(balance.amount) : undefined });
  const isReady = to.trim() !== "" && reason === null;
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (isReady && !isChecking) onReview();
      }}
    >
      <Input autoFocus autoComplete="off" autoCorrect="off" spellCheck={false} placeholder="Solana address" aria-label="Send to address" className="font-mono text-[12px]" value={to} onChange={(e) => setTo(e.target.value)} disabled={isChecking} />
      <div className="flex gap-2">
        <NumericInput decimals={balance?.decimals ?? 9} placeholder="Amount" aria-label={`Amount (${name})`} value={amount} onChange={setAmount} disabled={isChecking} />
        <Select
          value={asset}
          onValueChange={(v) => {
            setAsset(v);
            setAmount("");
          }}
          disabled={isChecking}
        >
          <SelectTrigger className="w-36" aria-label="What to send">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {sendAssets(tokens).map((a) => (
              <SelectItem key={a} value={a}>
                {sendName(a)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <p className="flex items-center gap-2 text-[12px] text-muted-foreground">
        You can send{" "}
        <span className="text-foreground tabular-nums">
          {balance ? balance.amount : "—"} {name}
        </span>
        {balance && Number(balance.amount) > 0 && (
          <button type="button" onClick={() => setAmount(balance.amount)} className="ml-auto rounded-sm px-1 text-[11px] font-medium text-primary hover:underline">
            Max
          </button>
        )}
      </p>
      {asset === SOL && <p className="text-[11px] text-muted-foreground">0.01 SOL stays in the wallet for network fees.</p>}
      {message && (
        <p role="alert" className="text-[12px] text-neg">
          {message}
        </p>
      )}
      <DialogFooter className="pt-2">
        <Button type="button" variant="ghost" onClick={close}>
          Cancel
        </Button>
        <Button type="submit" disabled={!isReady || isChecking}>
          {isChecking && <IconLoader2 className="animate-spin" aria-hidden />}
          {isChecking ? "Checking…" : amount !== "" && reason ? reason : "Review"}
        </Button>
      </DialogFooter>
    </form>
  );
}

/** What can be sent of `asset`; undefined until read. */
function useBalance(asset: string): TokenBalance | undefined {
  const [read, setRead] = useState<{ asset: string; balance: TokenBalance }>();
  useEffect(() => {
    let alive = true;
    source.spotBalance(asset === SOL ? SOL_MINT : asset).then(
      (b) => alive && setRead({ asset, balance: { ...b, amount: b.amount.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "") } }),
      () => {},
    );
    return () => {
      alive = false;
    };
  }, [asset]);
  return read?.asset === asset ? read.balance : undefined;
}

function Review({ preview: p, message, step, tx }: { preview: SendPreview; message: string | null; step: SendStep; tx: string | null }) {
  const url = explorerUrl({ venue: null, tx });
  return (
    <div className="flex flex-col gap-3 text-[13px]">
      <div>
        <p className="text-[11px] text-muted-foreground">Amount</p>
        <p className="text-[18px] font-medium tabular-nums select-text">
          {p.amount} {sendName(p.mint ?? SOL)}
        </p>
        {p.mint && <p className="font-mono text-[11px] break-all text-muted-foreground select-text">{p.mint}</p>}
      </div>
      <div>
        <p className="text-[11px] text-muted-foreground">To</p>
        <p aria-label={p.to} className="flex flex-wrap gap-x-2 rounded-md bg-panel-2 p-2 font-mono text-[15px] select-text">
          {inGroups(p.to).map((group, i) => (
            <span key={i}>{group}</span>
          ))}
        </p>
      </div>
      <dl className="grid grid-cols-[1fr_auto] gap-y-1 text-[12px] tabular-nums">
        <dt className="text-muted-foreground">Network fee, at most</dt>
        <dd>{decimal(p.networkFeeSol, 9)} SOL</dd>
        {p.accountCostSol > 0 && (
          <>
            <dt className="text-muted-foreground">New token account for the receiver</dt>
            <dd>{decimal(p.accountCostSol, 9)} SOL</dd>
          </>
        )}
      </dl>
      {step === "review" &&
        p.warnings.map((w) => (
          <p key={w} className="flex gap-2 text-[12px] text-warn">
            <IconAlertTriangle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden />
            {w}
          </p>
        ))}
      {step === "done" && <p role="status">Confirmed on Solana.</p>}
      {url && (
        <button type="button" onClick={() => void openExternal(url)} className="inline-flex items-center gap-1 self-start text-[12px] text-primary hover:underline">
          View transaction <IconExternalLink className="h-3 w-3" aria-hidden />
        </button>
      )}
      {message && (
        <p role="alert" className={step === "failed" ? "text-[12px] text-neg" : "text-[12px] text-warn"}>
          {message}
        </p>
      )}
    </div>
  );
}
