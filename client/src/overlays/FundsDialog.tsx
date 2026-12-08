import { useEffect, useState } from "react";
import { toast } from "sonner";
import { IconAlertTriangle, IconCheck, IconCircle, IconExternalLink, IconLoader2, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { NumericInput } from "@/components/ui/numeric-input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { source, toErrorDto } from "@/data/source";
import { formatNumber, formatUsd } from "@/lib/format";
import { ASSET_DECIMALS, CREDIT_WAIT_MS, FUNDS_RULES, isCredited, stepAfterError, type FundsAsset, type FundsStep } from "@/lib/funds";
import { openExternal } from "@/lib/persist";
import { authorize } from "@/lib/touchId";
import { fundsError } from "@/lib/trading";
import { cn } from "@/lib/utils";
import { BETA_CODE, PHOENIX_RENT_NOTE, activatePhoenix } from "@/lib/venueSetup";
import { VENUE_LABEL } from "@/model";
import { refreshWalletBalances, useAccount } from "@/store/account";
import { useMarket } from "@/store/market";
import { openFunds, useUi, type FundsDirection, type FundsVenue } from "@/store/ui";

/** SOL kept back on deposits for network fees and rent. */
const SOL_FEE_RESERVE = 0.01;
const WALLET_POLL_MS = 5_000;

const close = () => useUi.getState().set({ funds: null });

/** Deposit + Withdraw buttons for a venue; disabled without a wallet that can sign. */
export function FundsButtons({ venue, className }: { venue: FundsVenue; className?: string }) {
  const kind = useAccount((s) => s.wallet.kind);
  const canSign = kind === "key";
  const hint = canSign ? undefined : kind === "watch_only" ? "Watch-only wallet can't sign" : "Connect a wallet first";
  return (
    <span className={cn("flex gap-2", className)}>
      {(["deposit", "withdraw"] as const).map((d) => (
        <Button key={d} variant="secondary" size="sm" className="flex-1" disabled={!canSign} title={hint} onClick={() => openFunds(venue, d)}>
          {d === "deposit" ? "Deposit" : "Withdraw"}
        </Button>
      ))}
    </span>
  );
}

/** The app's one deposit/withdraw dialog (Phoenix + Pacifica), opened by `openFunds`. */
export function FundsDialog() {
  const funds = useUi((s) => s.funds);
  // remount per request so every open starts at a clean form
  return funds ? <FundsFlow key={`${funds.venue}-${funds.direction}`} venue={funds.venue} direction={funds.direction} /> : null;
}

type Move = { asset: FundsAsset; amount: number; before: number; sig: string | null; startedAt: number };

function FundsFlow({ venue, direction }: { venue: FundsVenue; direction: FundsDirection }) {
  const rules = FUNDS_RULES[venue];
  const [asset, setAsset] = useState<FundsAsset>("USDC");
  const [amount, setAmount] = useState("");
  const [step, setStep] = useState<FundsStep>("form");
  const [message, setMessage] = useState<string | null>(null);
  const [move, setMove] = useState<Move | null>(null);
  const [needsActivation, setNeedsActivation] = useState(false);
  const venueAccount = useAccount((s) => s.desk?.venues.find((v) => v.venue === venue));
  const balances = useAccount((s) => s.walletBalances);
  const solUsd = useSolUsd();
  const isDeposit = direction === "deposit";
  const verb = isDeposit ? "Deposit" : "Withdraw";
  const label = VENUE_LABEL[venue];

  const walletHas = balances ? (asset === "USDC" ? balances.usdc : Math.max(0, balances.sol - SOL_FEE_RESERVE)) : undefined;
  const available = isDeposit ? walletHas : asset === "USDC" ? venueAccount?.availableUsd : undefined;
  const min = rules.min[direction] || undefined;
  const reason = fundsError(amount, { asset, decimals: ASSET_DECIMALS[asset], min, available });

  // what to watch for the credit: venue collateral (deposit) or the wallet's asset (withdraw)
  const venueFunds = venueAccount ? (venueAccount.collateralUsd ?? venueAccount.equityUsd) : undefined;
  const walletAsset = balances ? (move?.asset === "SOL" ? balances.sol : balances.usdc) : undefined;
  const watched = isDeposit ? venueFunds : walletAsset;
  useCreditWatch(step, move, watched, isDeposit, solUsd, setStep, venue);

  const submit = async () => {
    if (reason) return;
    const n = Number(amount);
    const before = (isDeposit ? venueFunds : asset === "SOL" ? balances?.sol : balances?.usdc) ?? 0;
    setMessage(null);
    setStep("sending");
    const what = `${verb} ${amount} ${asset} ${isDeposit ? "to" : "from"} ${label}`;
    if (!(await authorize(what, { always: true }))) {
      setStep("form");
      setMessage("Approval cancelled. Nothing was sent.");
      return;
    }
    try {
      const sig = await send(venue, direction, asset, amount);
      setMove({ asset, amount: n, before, sig, startedAt: Date.now() });
      setStep("crediting");
      void refreshWalletBalances();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.code === BETA_CODE) useUi.getState().setVenueGate("pacifica", "beta_required");
      const next = stepAfterError(err);
      if (err.kind === "not_onboarded") useUi.getState().setVenueGate(venue, "not_onboarded");
      setNeedsActivation(err.kind === "not_onboarded" && venue === "phoenix");
      setStep(next.step);
      setMessage(next.message);
    }
  };

  const isBusy = step === "sending";
  return (
    <Dialog open onOpenChange={(o) => !o && !isBusy && close()}>
      <DialogContent className="sm:max-w-sm" showCloseButton={!isBusy}>
        <DialogHeader>
          <DialogTitle>
            {verb} {isDeposit ? "to" : "from"} {label}
          </DialogTitle>
          <DialogDescription>{rules.note[direction]}</DialogDescription>
        </DialogHeader>

        {step === "form" ? (
          <form
            id="funds-form"
            className="flex flex-col gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <div className="flex gap-2">
              <NumericInput
                autoFocus
                decimals={ASSET_DECIMALS[asset]}
                placeholder="Amount"
                aria-label={`${verb} amount (${asset})`}
                value={amount}
                onChange={setAmount}
              />
              <Select value={asset} onValueChange={(v) => setAsset(v as FundsAsset)} disabled={rules.assets.length < 2}>
                <SelectTrigger className="w-24" aria-label="Asset">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {rules.assets.map((a) => (
                    <SelectItem key={a} value={a}>
                      {a}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <AvailableLine
              label={isDeposit ? "In wallet" : `Available on ${label}`}
              value={available}
              asset={asset}
              onMax={available !== undefined && available > 0 ? () => setAmount(maxString(available, asset)) : undefined}
            />
            {message && (
              <p role="status" className="text-[12px] text-muted-foreground">
                {message}
              </p>
            )}
          </form>
        ) : (
          <Progress step={step} venue={venue} isDeposit={isDeposit} move={move} message={message} />
        )}

        <DialogFooter>
          <Footer
            step={step}
            verb={verb}
            reason={amount === "" ? null : reason}
            canSubmit={reason === null}
            needsActivation={needsActivation}
            onRetry={() => setStep("form")}
          />
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

async function send(venue: FundsVenue, direction: FundsDirection, asset: FundsAsset, amount: string): Promise<string | null> {
  if (venue === "phoenix") return source.phoenixFunds(direction, asset, amount);
  if (direction === "deposit") return source.pacificaDeposit(amount);
  await source.pacificaWithdraw(amount);
  return null;
}

/** Crediting: refresh wallet balances while waiting; done once the watched balance rises, slow after the wait. */
function useCreditWatch(
  step: FundsStep,
  move: Move | null,
  watched: number | undefined,
  isDeposit: boolean,
  solUsd: number | undefined,
  setStep: (s: FundsStep) => void,
  venue: FundsVenue,
) {
  const isWaiting = step === "crediting";
  useEffect(() => {
    if (!isWaiting || !move) return;
    const poll = setInterval(() => void refreshWalletBalances(), WALLET_POLL_MS);
    const slow = setTimeout(() => setStep("slow"), Math.max(0, move.startedAt + CREDIT_WAIT_MS - Date.now()));
    return () => {
      clearInterval(poll);
      clearTimeout(slow);
    };
  }, [isWaiting, move, setStep]);
  useEffect(() => {
    if (!move || (step !== "crediting" && step !== "slow")) return;
    const price = move.asset === "SOL" && isDeposit ? solUsd : undefined;
    if (!isCredited(isDeposit ? "deposit" : "withdraw", move.amount, move.before, watched, price)) return;
    setStep("done");
    void refreshWalletBalances();
    // funded now: the ticket's "not activated / deposit" gate no longer applies
    if (isDeposit) useUi.getState().setVenueGate(venue, null);
    toast.success(isDeposit ? `${VENUE_LABEL[venue]}: deposit credited` : `${VENUE_LABEL[venue]}: withdrawal received in your wallet`);
  }, [move, step, watched, isDeposit, solUsd, setStep, venue]);
}

function useSolUsd(): number | undefined {
  return useMarket((s) => s.tickers["pacifica:SOL"]?.mark ?? s.tickers["phoenix:SOL"]?.mark ?? undefined);
}

const maxString = (value: number, asset: FundsAsset) => {
  const d = asset === "USDC" ? 2 : 4;
  return String(Math.floor(value * 10 ** d) / 10 ** d);
};

function AvailableLine({ label, value, asset, onMax }: { label: string; value: number | undefined; asset: FundsAsset; onMax?: () => void }) {
  const text = value === undefined ? "—" : asset === "USDC" ? formatUsd(value) : `${formatNumber(value, 4)} SOL`;
  return (
    <p className="flex items-center gap-2 text-[12px] text-muted-foreground">
      {label} <span className="font-mono text-foreground tabular-nums">{text}</span>
      {onMax && (
        <button type="button" onClick={onMax} className="ml-auto rounded-sm px-1 text-[11px] font-medium text-primary hover:underline">
          Max
        </button>
      )}
    </p>
  );
}

type RowState = "pending" | "active" | "done" | "failed" | "warn";

function Progress({ step, venue, isDeposit, move, message }: { step: FundsStep; venue: FundsVenue; isDeposit: boolean; move: Move | null; message: string | null }) {
  const label = VENUE_LABEL[venue];
  const sentLabel = venue === "pacifica" && !isDeposit ? `Requested from ${label}` : "Sent and confirmed on Solana";
  const creditLabel = isDeposit ? `Credited to ${label}` : "Received in your wallet";
  const failedAt = step === "failed" || step === "unknown";
  const rows: { label: string; state: RowState; detail?: string }[] = [
    {
      label: "Approve with Touch ID or password",
      // venue checks (simulation) run before Touch ID, so a rejection never reached approval;
      // "unknown" means it was signed and sent
      state: step === "sending" ? "active" : step === "failed" ? "pending" : "done",
    },
    {
      label: sentLabel,
      state: step === "sending" ? "pending" : failedAt ? (step === "unknown" ? "warn" : "failed") : "done",
      detail: step === "sending" ? "Usually under 30 seconds" : undefined,
    },
    {
      label: creditLabel,
      state: step === "done" ? "done" : step === "crediting" ? "active" : step === "slow" ? "warn" : "pending",
      detail:
        step === "slow"
          ? `Not showing yet. It still arrives on its own; balances update automatically.`
          : step === "crediting"
            ? "Watching balances…"
            : undefined,
    },
  ];
  return (
    <div className="flex flex-col gap-3">
      <ol className="flex flex-col gap-2.5" aria-live="polite">
        {rows.map((r) => (
          <li key={r.label} className="flex gap-2.5 text-[13px]">
            <RowIcon state={r.state} />
            <div className="flex flex-col">
              <span className={cn(r.state === "pending" && "text-muted-foreground")}>{r.label}</span>
              {r.detail && <span className="text-[11px] text-muted-foreground">{r.detail}</span>}
            </div>
          </li>
        ))}
      </ol>
      {move && (
        <p className="font-mono text-[12px] text-muted-foreground tabular-nums">
          {formatNumber(move.amount, move.asset === "USDC" ? 2 : 4)} {move.asset}
          {move.sig && (
            <button
              type="button"
              onClick={() => void openExternal(`https://solscan.io/tx/${move.sig}`)}
              className="ml-2 inline-flex items-center gap-1 font-sans text-primary hover:underline"
            >
              View transaction <IconExternalLink className="h-3 w-3" aria-hidden />
            </button>
          )}
        </p>
      )}
      {message && (
        <p role="alert" className={cn("text-[12px]", step === "unknown" ? "text-warn" : "text-neg")}>
          {message}
        </p>
      )}
    </div>
  );
}

function RowIcon({ state }: { state: RowState }) {
  const cls = "mt-0.5 h-4 w-4 shrink-0";
  if (state === "active") return <IconLoader2 className={cn(cls, "animate-spin text-primary")} aria-label="In progress" />;
  if (state === "done") return <IconCheck className={cn(cls, "text-pos")} aria-label="Done" />;
  if (state === "failed") return <IconX className={cn(cls, "text-neg")} aria-label="Failed" />;
  if (state === "warn") return <IconAlertTriangle className={cn(cls, "text-warn")} aria-label="Check" />;
  return <IconCircle className={cn(cls, "text-muted-foreground")} aria-label="Waiting" />;
}

function Footer(p: { step: FundsStep; verb: string; reason: string | null; canSubmit: boolean; needsActivation: boolean; onRetry: () => void }) {
  const [activating, setActivating] = useState(false);
  if (p.step === "form")
    return (
      <>
        <Button variant="ghost" onClick={close}>
          Cancel
        </Button>
        <Button type="submit" form="funds-form" disabled={!p.canSubmit}>
          {p.reason ?? p.verb}
        </Button>
      </>
    );
  if (p.step === "sending")
    return (
      <Button disabled>
        <IconLoader2 className="animate-spin" aria-hidden />
        Waiting for approval…
      </Button>
    );
  if (p.step === "failed")
    return (
      <>
        <Button variant={p.needsActivation ? "ghost" : "default"} onClick={p.onRetry}>
          Try again
        </Button>
        {p.needsActivation && (
          <Button
            disabled={activating}
            title={PHOENIX_RENT_NOTE}
            onClick={async () => {
              setActivating(true);
              await activatePhoenix();
              setActivating(false);
              // activated (gate cleared): straight back to the amount form
              if (!useUi.getState().venueGates.phoenix) p.onRetry();
            }}
          >
            {activating && <IconLoader2 className="animate-spin" aria-hidden />}
            Activate Phoenix
          </Button>
        )}
      </>
    );
  // crediting / slow / done / unknown: nothing to retry blindly; closing keeps watching via the app
  return <Button onClick={close}>{p.step === "done" ? "Done" : "Close"}</Button>;
}
