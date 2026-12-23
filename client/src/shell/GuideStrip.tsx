import { toast } from "sonner";
import { IconCheck, IconChevronDown, IconCircle, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { source } from "@/data/source";
import { useFills } from "@/lib/fills";
import { guideSteps, type GuideStep, type StepId } from "@/lib/guide";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { addWidgetToBoard } from "@/overlays/WidgetPalette";
import { canTrade, useAccount, useDesk } from "@/store/account";
import { useBoards, type WidgetType } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { openFunds, openSettings, useUi } from "@/store/ui";

const POLL_MS = 15_000;

const dismiss = () => useSettings.getState().set({ showGuide: false });
export const openGuide = () => useSettings.getState().set({ showGuide: true });

/** The widget on the open board, added when it isn't there. */
function showWidget(type: WidgetType) {
  const { boards, activeBoardId, focusWidget } = useBoards.getState();
  const widget = boards.find((b) => b.id === activeBoardId)?.widgets.find((w) => w.type === type);
  if (!widget) return addWidgetToBoard(type);
  useUi.getState().set({ view: "board" });
  focusWidget(widget.id);
}

async function copyAddress() {
  const { pubkey } = useAccount.getState().wallet;
  if (!pubkey) return openSettings("wallet");
  await navigator.clipboard.writeText(pubkey);
  toast.success("Wallet address copied", { description: pubkey });
}

type Action = { label: string; run: () => void };
const ACTIONS: Record<StepId, Action[]> = {
  wallet: [{ label: "Wallet settings", run: () => openSettings("wallet") }],
  backup: [{ label: "Export key", run: () => openSettings("wallet") }],
  fund: [{ label: "Copy address", run: () => void copyAddress() }],
  deposit: [
    { label: "Phoenix", run: () => openFunds("phoenix", "deposit") },
    { label: "Pacifica", run: () => openFunds("pacifica", "deposit") },
    { label: "Hyperliquid", run: () => openSettings("venues") },
  ],
  order: [{ label: "Order ticket", run: () => showWidget("order-ticket") }],
  stop: [{ label: "Positions", run: () => showWidget("positions") }],
};

/** One line above the board on the way to a first trade. Dismissed for good; More › First trade guide brings it back. */
export function GuideStrip() {
  const isShown = useSettings((s) => s.onboarded && s.showGuide);
  // the data source isn't there before the wallet is
  const isLoaded = useAccount((s) => s.walletLoaded);
  return isShown && isLoaded ? <Guide /> : null;
}

function Guide() {
  const wallet = useAccount((s) => s.wallet);
  const balances = useAccount((s) => s.walletBalances);
  const { venues } = useDesk();
  const { fills } = useFills();
  const { data: log } = usePoll(() => source.orderLog(), POLL_MS, [wallet.pubkey]);
  const steps = guideSteps({ wallet, balances, venues, fills: fills?.length ?? 0, log: log ?? [] });
  const next = steps.find((s) => !s.isDone);
  return (
    <div role="region" aria-label="First trade guide" className="mx-2 mb-2 flex items-center gap-3 rounded-window bg-panel-2/60 px-3 py-2 text-[12px]">
      <span className="shrink-0 text-muted-foreground tabular-nums">
        First trade · {steps.filter((s) => s.isDone).length} of {steps.length}
      </span>
      <span className="min-w-0 flex-1 truncate" title={next?.detail}>
        {next ? (
          <>
            {next.title} <span className="text-muted-foreground">{next.detail}</span>
          </>
        ) : (
          "All done. You have made a trade and set a stop."
        )}
      </span>
      {next && <Actions step={next} />}
      <Popover>
        <PopoverTrigger asChild>
          <Button variant="ghost" size="xs">
            All steps <IconChevronDown aria-hidden />
          </Button>
        </PopoverTrigger>
        <PopoverContent align="end" className="w-96">
          <ol className="flex flex-col gap-2.5 text-[12px]" aria-label="Steps to a first trade">
            {steps.map((s) => (
              <Step key={s.id} step={s} />
            ))}
          </ol>
        </PopoverContent>
      </Popover>
      <Button variant="ghost" size="icon-xs" aria-label="Close the guide" title="Close. More › First trade guide opens it again" onClick={dismiss}>
        <IconX aria-hidden />
      </Button>
    </div>
  );
}

function Step({ step }: { step: GuideStep }) {
  const Icon = step.isDone ? IconCheck : IconCircle;
  return (
    <li className="flex gap-2.5">
      <Icon className={cn("mt-0.5 h-4 w-4 shrink-0", !step.isDone && "text-muted-foreground")} aria-label={step.isDone ? "Done" : "To do"} />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <span className={cn(step.isDone && "text-muted-foreground")}>{step.title}</span>
        {!step.isDone && (
          <>
            <span className="text-[11px] text-muted-foreground">{step.detail}</span>
            <span className="flex gap-1">
              <Actions step={step} />
            </span>
          </>
        )}
      </div>
    </li>
  );
}

function Actions({ step }: { step: GuideStep }) {
  const canSign = useAccount((s) => canTrade(s.wallet));
  return ACTIONS[step.id].map((a) => (
    <Button key={a.label} variant="secondary" size="xs" disabled={!canSign && step.id !== "wallet"} onClick={a.run}>
      {a.label}
    </Button>
  ));
}
