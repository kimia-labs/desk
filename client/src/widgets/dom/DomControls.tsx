import { useState, type ReactNode } from "react";
import { IconArrowsExchange, IconFocusCentered, IconLoader2, IconRefresh, IconSnowflake } from "@tabler/icons-react";
import { NumericInput } from "@/components/ui/numeric-input";
import { stepDecimals } from "@/lib/trading";
import { cn } from "@/lib/utils";
import type { Market } from "@/model";
import { sizeWire } from "./actions";
import type { DomConfig, LotSize } from "./config";
import type { DomAction } from "./controlActions";

const LOT_STEPS = [1, 2, 5, 10];
const LOTS_DECIMALS = 0;

type Tone = "pos" | "neg" | "warn";
type ActionButton = { action: DomAction; label: string; tone?: Tone };

const TONE: Record<Tone, string> = {
  pos: "bg-pos/15 text-pos hover:bg-pos/25",
  neg: "bg-neg/15 text-neg hover:bg-neg/25",
  warn: "bg-warn/15 text-warn hover:bg-warn/25",
};

const chip =
  "h-[22px] min-w-0 truncate rounded-sm bg-panel-2/60 px-1.5 text-[10px] font-medium uppercase tracking-wide text-foreground outline-none hover:bg-panel-2 focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50";
/** five to a row: no side padding so "+10" fits at the narrowest width */
const stepChip = cn(chip, "px-0 tracking-normal");

const MARKET_ACTIONS: ActionButton[] = [
  { action: "mktBuy", label: "Mkt. buy", tone: "pos" },
  { action: "mktSell", label: "Mkt. sell", tone: "neg" },
  { action: "bestBid", label: "Best bid", tone: "pos" },
  { action: "bestAsk", label: "Best ask", tone: "neg" },
];

type Props = {
  config: DomConfig;
  patch: (p: Partial<DomConfig>) => void;
  lots: LotSize;
  patchLots: (p: Partial<LotSize>) => void;
  size: number;
  market: Market;
  frozen: boolean;
  flight: { phase: "sending" | "checking" } | null;
  refreshing: boolean;
  onAction: (action: DomAction) => void;
  onCentre: () => void;
  onRefresh: () => void;
  onFreeze: () => void;
  onCheck: () => void;
};

export function DomControls(p: Props) {
  return (
    <div className="flex shrink-0 flex-col gap-1 border-b border-line px-1.5 py-1.5">
      <div className="flex flex-wrap justify-between gap-x-2 gap-y-1">
        <SizeGroup {...p} />
        <PositionGroup {...p} />
      </div>
      <FlightStatus flight={p.flight} refreshing={p.refreshing} onCheck={p.onCheck} />
    </div>
  );
}

/** min width lets both groups sit side by side at the default widget size */
const group = "min-w-[9.5rem] max-w-[20rem] flex-1 gap-[3px]";

function SizeGroup({ lots: { lots, multiplier }, patchLots, size, market, onAction }: Props) {
  return (
    <div className={cn(group, "flex flex-col")}>
      <div className="grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-end gap-1 text-[10px] uppercase tracking-wide text-muted-foreground">
        <LabelledNumber label="Lots" decimals={LOTS_DECIMALS} value={lots} onCommit={(n) => patchLots({ lots: n })} />
        <span aria-hidden className="pb-1">
          ×
        </span>
        <LabelledNumber label="Multiplier" decimals={market.lot ? stepDecimals(market.lot, 0) : undefined} value={multiplier} onCommit={(n) => patchLots({ multiplier: n })} />
      </div>
      <div className="grid grid-cols-5 gap-[3px]">
        {LOT_STEPS.map((n) => (
          <button key={n} type="button" className={stepChip} onClick={() => patchLots({ lots: lots + n })}>
            +{n}
          </button>
        ))}
        <button type="button" className={stepChip} onClick={() => patchLots({ lots: 0 })}>
          Clr
        </button>
      </div>
      <p className="truncate text-[10px] uppercase tracking-wide text-muted-foreground" title="Order size: lots × multiplier">
        Lots: <span className="normal-case text-foreground">{size > 0 ? `${sizeWire(size, market)} ${market.symbol}` : "-"}</span>
      </p>
      <MarketActions onAction={onAction} />
    </div>
  );
}

/** 2-col grid; the cancel column stacks ask / all / bid like the ladder. */
function PositionGroup(p: Props) {
  return (
    <div className={cn(group, "grid grid-cols-2 content-end")}>
      <FlagToggle label="Post" pressed={p.config.post} onChange={(post) => p.patch({ post })} />
      <FlagToggle label="Reduce" pressed={p.config.reduce} onChange={(reduce) => p.patch({ reduce })} />
      <ActionChip action="flatten" label="Flatten" tone="warn" onAction={p.onAction} />
      <ActionChip action="cancelAsk" label="Cancel ask" tone="neg" onAction={p.onAction} />
      <ActionChip action="reverse" label="Reverse" onAction={p.onAction} />
      <ActionChip action="cancelAll" label="Cancel all" onAction={p.onAction} />
      <ViewToggles {...p} />
      <ActionChip action="cancelBid" label="Cancel bid" tone="pos" onAction={p.onAction} />
    </div>
  );
}

function ViewToggles({ config, patch, frozen, onCentre, onRefresh, onFreeze }: Props) {
  return (
    <span className="flex items-center gap-px text-muted-foreground">
      <IconToggle label="Auto-centre" pressed={config.autoCenter} onClick={() => (config.autoCenter ? patch({ autoCenter: false }) : onCentre())}>
        <IconFocusCentered />
      </IconToggle>
      <IconToggle label="Refresh" onClick={onRefresh}>
        <IconRefresh />
      </IconToggle>
      <IconToggle label="Freeze" pressed={frozen} warn onClick={onFreeze}>
        <IconSnowflake />
      </IconToggle>
      <IconToggle label="Flip sides" pressed={config.flip} onClick={() => patch({ flip: !config.flip })}>
        <IconArrowsExchange />
      </IconToggle>
    </span>
  );
}

function MarketActions({ onAction }: { onAction: (a: DomAction) => void }) {
  return (
    <div className="grid grid-cols-2 gap-[3px]">
      {MARKET_ACTIONS.map((a) => (
        <ActionChip key={a.action} {...a} onAction={onAction} />
      ))}
    </div>
  );
}

function ActionChip({ action, label, tone, onAction }: ActionButton & { onAction: (a: DomAction) => void }) {
  return (
    <button type="button" className={cn(chip, tone && TONE[tone])} onClick={() => onAction(action)}>
      {label}
    </button>
  );
}

/** Keeps the typed text (e.g. "0.") while committing its number; empty commits nothing. */
function LabelledNumber({ label, decimals, value, onCommit }: { label: string; decimals?: number; value: number; onCommit: (n: number) => void }) {
  const [draft, setDraft] = useState(String(value));
  const [shown, setShown] = useState(value);
  if (value !== shown) {
    setShown(value);
    if (Number(draft) !== value) setDraft(String(value));
  }
  const change = (text: string) => {
    setDraft(text);
    if (text !== "") onCommit(Number(text));
  };
  return (
    <label className="flex min-w-0 flex-col gap-px">
      <span className="truncate leading-3">{label}</span>
      <NumericInput
        aria-label={label}
        decimals={decimals}
        value={draft}
        onChange={change}
        className="h-[22px] w-full min-w-0 rounded-sm border border-line bg-surface px-1 text-right tabular-nums text-[11px] text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring md:text-[11px] dark:bg-surface"
      />
    </label>
  );
}

function FlagToggle({ label, pressed, onChange }: { label: string; pressed: boolean; onChange: (v: boolean) => void }) {
  return (
    <button type="button" aria-pressed={pressed} className={cn(chip, "px-2", pressed && "bg-primary text-primary-foreground hover:bg-primary/90")} onClick={() => onChange(!pressed)}>
      {label}
    </button>
  );
}

type IconToggleProps = { label: string; pressed?: boolean; /** pressed reads as a warning (frozen feed) */ warn?: boolean; onClick: () => void; children: ReactNode };

function IconToggle({ label, pressed, warn, onClick, children }: IconToggleProps) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={pressed}
      onClick={onClick}
      className={cn(
        "grid h-[22px] min-w-0 flex-1 place-items-center rounded-sm outline-none hover:bg-panel-2 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring [&_svg]:size-3.5",
        pressed && (warn ? "bg-warn/20 text-warn" : "bg-panel-2 text-foreground"),
      )}
    >
      {children}
    </button>
  );
}

function FlightStatus({ flight, refreshing, onCheck }: { flight: Props["flight"]; refreshing: boolean; onCheck: () => void }) {
  if (!flight) return null;
  if (flight.phase === "sending") {
    return (
      <div role="status" className="flex items-center gap-1 text-[11px] text-muted-foreground">
        <IconLoader2 className="size-3 animate-spin" aria-hidden /> Submitting…
      </div>
    );
  }
  return (
    <div role="status" className="flex items-center justify-between gap-2 rounded-sm bg-warn/10 px-2 py-1 text-[11px] text-warn">
      <span>Not confirmed yet. Don't place it again.</span>
      <button type="button" className={chip} disabled={refreshing} onClick={onCheck}>
        {refreshing ? "Checking…" : "Check"}
      </button>
    </div>
  );
}
