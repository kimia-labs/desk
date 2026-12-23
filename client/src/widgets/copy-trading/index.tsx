import { useEffect, useReducer, useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { WalletGate, WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import type { CopyEntry, CopyFollow, CopyState, CopyStatus } from "@/gen";
import { formatTimeAgo, formatUsd, shortKey } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { useNow } from "@/lib/useNow";
import { startPoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { useAccount } from "@/store/account";
import { useSession } from "@/store/session";
import type { WidgetModule } from "@/widgets/types";
import { CopyFormDialog } from "./CopyFormDialog";
import { copyLimits, nameOf, stopText } from "./copyForm";

const POLL_MS = 3_000;

export const STATUS_TEXT: Record<CopyStatus, string> = { skipped: "Skipped", sending: "Sending", copied: "Copied", failed: "Failed", unknown: "Not confirmed" };
const STATUS_TONE: Record<CopyStatus, string> = { skipped: "text-muted-foreground", sending: "", copied: "text-pos", failed: "text-neg", unknown: "text-warn" };

export const RISK =
  "Desk will trade with your money without asking each time. The wallet can lose, trade against its followers or buy tokens to sell them to you, and you always get a later price. You can lose all you allow here. Desk stops at your limits, and Panic switches it off.";

function FollowRow({ follow, onSwitch, onEdit, onRemove }: { follow: CopyFollow; onSwitch: (on: boolean) => void; onEdit: () => void; onRemove: () => void }) {
  const { config: c, on } = follow;
  const size = c.size.type === "fixed" ? `${formatUsd(c.size.value)} a trade` : `${c.size.value}% of theirs, at most ${formatUsd(c.maxTradeUsd)}`;
  return (
    <li className="flex flex-col gap-1 border-b border-line px-3 py-2">
      <div className="flex items-center gap-2">
        <span className="min-w-0 truncate font-medium">{c.name}</span>
        <span className="truncate font-mono text-[11px] text-muted-foreground">{shortKey(c.address)}</span>
        <span className="ml-auto whitespace-nowrap text-[11px] text-muted-foreground">{c.source === "solana" ? "Solana spot" : "Hyperliquid perps"}</span>
        <Switch checked={on} onCheckedChange={onSwitch} aria-label={`Copy ${c.name}`} />
      </div>
      <div className="flex flex-wrap items-center gap-x-3 text-[11px] tabular-nums text-muted-foreground">
        <span>{size}</span>
        <span>
          Today {formatUsd(follow.spentTodayUsd)} of {formatUsd(c.maxDayUsd)}
        </span>
        <span>
          Open {formatUsd(follow.openUsd)} of {formatUsd(c.maxOpenUsd)}
        </span>
        {c.source === "hyperliquid" && <span className={cn(c.stopLossPct === null && "text-warn")}>{c.stopLossPct === null ? "No stop-loss" : `Stop-loss ${c.stopLossPct}%`}</span>}
        <span>{c.copyExits ? "Copies exits" : "Entries only"}</span>
        <span className="ml-auto flex gap-1">
          <Button size="xs" variant="ghost" onClick={onEdit}>
            Limits
          </Button>
          <Button size="xs" variant="ghost" onClick={onRemove}>
            Remove
          </Button>
        </span>
      </div>
      {follow.problem && <p className="text-[11px] text-warn">Their trades can't be read right now: {follow.problem}</p>}
    </li>
  );
}

export function LogRow({ entry: e, name, now }: { entry: CopyEntry; name: string; now: number }) {
  return (
    <li className="flex flex-col px-3 py-1.5">
      <div className="flex items-center gap-2">
        <span className="min-w-0 truncate">{e.what}</span>
        <span className="truncate text-muted-foreground">{name}</span>
        <span className="ml-auto tabular-nums">{e.usd !== null && formatUsd(e.usd)}</span>
        <span className={cn("whitespace-nowrap", STATUS_TONE[e.status])}>{STATUS_TEXT[e.status]}</span>
        <span className="w-[5ch] text-right tabular-nums text-muted-foreground">{formatTimeAgo(e.at, now)}</span>
      </div>
      {e.note && <span className="text-[11px] text-muted-foreground">{e.note}</span>}
    </li>
  );
}

function CopyTrading() {
  const now = useNow();
  const mode = useSession((s) => s.mode);
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const [state, setState] = useState<CopyState | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let isCurrent = true;
    setState(null);
    const stop = startPoll(async () => {
      try {
        const next = await source.copyList();
        if (!isCurrent) return;
        setState(next);
        setError(null);
      } catch (e) {
        if (isCurrent) setError(toErrorDto(e).message);
      }
    }, POLL_MS);
    return () => {
      isCurrent = false;
      stop();
    };
  }, [pubkey, attempt]);
  const [editing, setEditing] = useState<CopyFollow | "new" | null>(null);
  const [enabling, setEnabling] = useState<CopyFollow | null>(null);
  const [removing, setRemoving] = useState<CopyFollow | null>(null);

  if (!state) return error ? <WidgetError message={`Couldn't load copy trading: ${error}`} onRetry={retry} /> : <WidgetLoading rows={3} />;
  const act = async (change: () => Promise<CopyState>) => {
    try {
      setState(await change());
      return true;
    } catch (e) {
      toast.error(toErrorDto(e).message, { duration: Infinity });
      return false;
    }
  };
  const enable = async ({ id, config }: CopyFollow) => {
    if (await authorize(`Copy ${config.name}`)) await act(() => source.copySetOn(id, true));
  };

  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <div className="flex items-start gap-3 border-b border-line px-3 py-2">
        <p className={cn("text-[11px]", mode.mode === "every_trade" ? "text-warn" : "text-muted-foreground")}>{copyLimits(mode)}</p>
        <Button size="xs" variant="secondary" className="ml-auto" onClick={() => setEditing("new")}>
          Follow a wallet
        </Button>
      </div>
      {state.follows.length === 0 ? (
        <WidgetEmpty message="No wallets followed. Copies stay off until you switch one on." />
      ) : (
        <ul>
          {state.follows.map((f) => (
            <FollowRow
              key={f.id}
              follow={f}
              onSwitch={(on) => (on ? setEnabling(f) : void act(() => source.copySetOn(f.id, false)))}
              onEdit={() => setEditing(f)}
              onRemove={() => setRemoving(f)}
            />
          ))}
        </ul>
      )}
      {state.log.length > 0 && (
        <>
          <div className="px-3 pt-2 pb-1 text-muted-foreground">Their trades</div>
          <ul>
            {state.log.map((e) => (
              <LogRow key={e.id} entry={e} name={nameOf(state, e.followId)} now={now} />
            ))}
          </ul>
        </>
      )}
      {editing && (
        <CopyFormDialog
          follow={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
          onSave={(config) => act(() => (editing === "new" ? source.copyAdd(config) : source.copyUpdate(editing.id, config)))}
        />
      )}
      <ConfirmDialog
        open={enabling !== null}
        onOpenChange={(open) => !open && setEnabling(null)}
        title={`Copy ${enabling?.config.name ?? "this wallet"} automatically?`}
        description={`${RISK} ${enabling ? stopText(enabling.config) : ""} At most ${formatUsd(enabling?.config.maxTradeUsd ?? 0)} a trade, ${formatUsd(enabling?.config.maxDayUsd ?? 0)} a day and ${formatUsd(enabling?.config.maxOpenUsd ?? 0)} open.`}
        confirmLabel="Start copying"
        onConfirm={() => enabling && void enable(enabling)}
      />
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={`Stop following ${removing?.config.name ?? "this wallet"}?`}
        description="Its limits and list are deleted. What Desk bought for it stays yours, and Desk won't sell it when they do."
        confirmLabel="Remove"
        onConfirm={() => removing && void act(() => source.copyRemove(removing.id))}
      />
    </div>
  );
}

const copyTrading: WidgetModule<Record<string, never>> = {
  type: "copy-trading",
  title: "Copy trading",
  group: "Place trades",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 5, h: 10 },
  minSize: { w: 4, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Repeats trades of public wallets within your limits. Each followed wallet has its own limits, and starts switched off.</p>,
  View: () => (
    <WalletGate action="copy trades">
      <CopyTrading />
    </WalletGate>
  ),
};

export default copyTrading;
