import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { tickerSub, useSubs } from "@/data/connect";
import { source } from "@/data/source";
import type { AlgoState, AlgoStatus, DeadManStatus } from "@/gen";
import { active, fired, type AlertRule, type Conditions } from "@/lib/alertRules";
import { notifyUser } from "@/lib/notify";
import { DEFAULT_HOLD_HOURS, arbRows } from "@/lib/pairs";
import type { Market, Sub } from "@/model";
import { startPoll } from "@/lib/usePoll";
import { settleSwaps } from "@/lib/spotTrade";
import { quitText } from "@/shell/quitText";
import { twapsOf } from "@/lib/venueTwaps";
import { runPanic } from "@/shell/PanicMenu";
import { SOL_PRICE_SUBS, hasWallet, useAccount, usePositions } from "@/store/account";
import { pushAlert, useAlerts } from "@/store/alerts";
import { refreshLossLimit } from "@/store/lossLimit";
import { marketById, useMarket } from "@/store/market";
import { useSession } from "@/store/session";
import { useSettings } from "@/store/settings";
import { announceUpdate } from "@/store/updates";
import { useSampledTickers } from "@/store/useSampledTickers";
import { algoName, endedText, unlockLines } from "@/widgets/algos/algoView";

const CHECK_MS = 5_000;
const SWAP_CHECK_MS = 30_000;

/** Runs for the whole app, whatever board is open: alert rules, failed algos, the loss limit, notices from Rust, the update check and the quit question. */
export function Watchdogs() {
  useAlertRules();
  useAlgoFailures();
  useAlgoLockReport();
  useLossLimitWatch();
  useNotices();
  useSubs(useAccount((s) => hasWallet(s.wallet)) ? SOL_PRICE_SUBS : []);
  useUnconfirmedSwapCheck();
  useUnconfirmedSendCheck();
  useEffect(() => void announceUpdate(), []);
  const phoenixFee = useSettings((s) => s.phoenixFee);
  useEffect(() => void source.phoenixFeeSet(phoenixFee).catch((e) => console.error("phoenix fee not set", e)), [phoenixFee]);
  return <QuitDialog />;
}

/** Rust looks up sends without a known result, also from before a restart, and tells the user by a notice. */
function useUnconfirmedSendCheck() {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  useEffect(() => {
    if (!pubkey) return;
    return startPoll(() => source.ownTransfers(), SWAP_CHECK_MS);
  }, [pubkey]);
}

function useUnconfirmedSwapCheck() {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  useEffect(() => {
    const check = () => void settleSwaps().catch((e) => console.error("swap check failed", e));
    check();
    const timer = setInterval(check, SWAP_CHECK_MS);
    return () => clearInterval(timer);
  }, [pubkey]);
}

function subsFor(rules: AlertRule[], markets: Market[]): Sub[] {
  return rules.flatMap((r): Sub[] => {
    const m = "marketId" in r ? marketById(r.marketId) : undefined;
    if (r.kind === "price" && m) return [tickerSub(m)];
    if (r.kind === "whale" && m) return [{ type: "trades", venue: m.venue, symbol: m.symbol }];
    if (r.kind === "launch") return [{ type: "launches" }];
    if (r.kind === "funding") return arbRows(markets, {}, DEFAULT_HOLD_HOURS).flatMap((a) => [tickerSub(a.pacifica), tickerSub(a.phoenix)]);
    return [];
  });
}

function useAlertRules() {
  const rules = useAlerts((s) => s.rules);
  const markets = useMarket((s) => s.markets);
  useSubs(useMemo(() => subsFor(rules, markets), [rules, markets]));
  const tickers = useSampledTickers();
  const trades = useMarket((s) => s.trades);
  const launches = useMarket((s) => s.launches);
  const positions = usePositions();
  const since = useRef(Date.now());
  const last = useRef(new Map<string, Conditions>());

  useEffect(() => {
    const arb = rules.some((r) => r.kind === "funding") ? arbRows(markets, tickers, DEFAULT_HOLD_HOURS) : [];
    const snap = { since: since.current, tickers, arb, trades, launches, positions };
    const next = new Map<string, Conditions>();
    for (const rule of rules) {
      const now = active(rule, snap);
      const before = last.current.get(rule.id);
      // first pass per rule only primes: conditions already true at add/start don't fire
      if (before) for (const [key, text] of fired(before, now)) pushAlert(rule.kind, key, text);
      next.set(rule.id, now);
    }
    last.current = next;
  }, [rules, markets, tickers, trades, launches, positions]);
}

/** A stopped trailing stop or TWAP must not go unnoticed because the Algos widget is closed. */
function useAlgoFailures() {
  useEffect(() => {
    const last = new Map<string, AlgoStatus>();
    const check = async () => {
      const list: AlgoState[] = await source.algoList().catch(() => []);
      for (const a of list) {
        const text = endedText(a, last.get(a.id));
        if (text) notifyUser(text, { id: `algo-${a.id}`, duration: Infinity });
        last.set(a.id, a.status);
      }
    };
    void check();
    const timer = setInterval(check, CHECK_MS);
    return () => clearInterval(timer);
  }, []);
}

// description: a toast updated under the same id keeps its old one otherwise
const LOCK_TOAST = { id: "algos-lock", duration: Infinity, description: undefined };

/** Algos need the trade key, which leaves memory when Desk locks or the Mac sleeps. Says so then, and what became of them after the unlock. */
function useAlgoLockReport() {
  const isUnlocked = useSession((s) => s.isUnlocked);
  const waiting = useRef(new Set<string>());
  useEffect(
    () =>
      source.onSessionLocked(async () => {
        const list: AlgoState[] = await source.algoList().catch(() => []);
        const running = list.filter((a) => a.status === "running");
        running.forEach((a) => waiting.current.add(a.id));
        if (running.length > 0) notifyUser(`Desk locked: ${running.map((a) => algoName(a.spec)).join(", ")} wait until you unlock. Stop-losses already set stay on the venue.`, LOCK_TOAST);
      }),
    [],
  );
  useEffect(() => {
    void (async () => {
      const list: AlgoState[] = await source.algoList().catch(() => []);
      if (!isUnlocked) {
        // first look after a launch: restored algos never go on by themselves
        const paused = list.filter((a) => a.status === "paused");
        if (waiting.current.size === 0 && paused.length > 0) toast.warning(`Paused: ${paused.map((a) => algoName(a.spec)).join(", ")}. Resume in Algos. Stop-losses already set stay on the venue.`, LOCK_TOAST);
        return;
      }
      const lines = unlockLines(
        list.filter((a) => a.status === "paused" || waiting.current.has(a.id)),
        useAccount.getState().desk,
      );
      waiting.current.clear();
      if (lines.length === 0) return void toast.dismiss(LOCK_TOAST.id);
      toast.warning("Desk is unlocked", {
        ...LOCK_TOAST,
        description: (
          <ul className="flex flex-col gap-1">
            {lines.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
        ),
      });
    })();
  }, [isUnlocked]);
}

function useLossLimitWatch() {
  useEffect(() => {
    let wasLocked: boolean | undefined;
    const check = async () => {
      const s = await refreshLossLimit().catch(() => null);
      if (!s) return;
      // Rust tells the user; with Desk locked, runPanic asks for the unlock first
      if (s.locked && wasLocked === false && s.flatten) void runPanic("flatten", "loss_limit");
      wasLocked = s.locked;
    };
    void check();
    const timer = setInterval(check, CHECK_MS);
    return () => clearInterval(timer);
  }, []);
}

/** Rust already sent each as a notification; here they stay until dismissed. */
function useNotices() {
  useEffect(() => {
    const show = async () =>
      (await source.noticesTake().catch(() => [])).forEach((text) => {
      toast.warning(text, { duration: Infinity });
      // it may be about a swap Desk made by itself: journal it now
      void settleSwaps().catch(() => {});
    });
    const off = source.onNotice(() => void show());
    void show();
    return off;
  }, []);
}

const hasOrders = (a: AlgoState) => a.status === "running" && (a.resting != null || a.ladder.length > 0);

function QuitDialog() {
  const [running, setRunning] = useState(0);
  const [isOpen, setOpen] = useState(false);
  const [left, setLeft] = useState<string[]>([]);
  const [autoCancel, setAutoCancel] = useState<DeadManStatus>();
  const twaps = twapsOf(useAccount((s) => s.desk));
  useEffect(
    () =>
      source.onQuitRequested((n) => {
        setRunning(n);
        setOpen(true);
        source.deadManGet().then(setAutoCancel, () => {});
      }),
    [],
  );
  const quit = async () => {
    const { mode, isUnlocked, ensureUnlocked } = useSession.getState();
    const algos: AlgoState[] = await source.algoList().catch(() => []);
    // pulling an order needs the key; without it the user sees below what stays
    if (mode.mode === "session" && !isUnlocked && algos.some(hasOrders)) await ensureUnlocked();
    setLeft(await source.quit(false));
  };
  return (
    <>
      <ConfirmDialog
        open={isOpen}
        onOpenChange={setOpen}
        {...quitText(running, twaps, autoCancel)}
        onConfirm={() => void quit()}
      />
      <ConfirmDialog
        open={left.length > 0}
        onOpenChange={(open) => !open && setLeft([])}
        title="Quit and leave these behind?"
        description={`Desk could not finish: ${left.join(", ")}. Orders can still fill while Desk is closed. Algos are paused.`}
        confirmLabel="Quit anyway"
        onConfirm={() => void source.quit(true)}
      />
    </>
  );
}
