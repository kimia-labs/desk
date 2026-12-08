import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { WidgetEmpty } from "@/board/WidgetStates";
import { formatNumber } from "@/lib/format";
import { setTpsl } from "@/lib/tradeActions";
import { stepDecimals } from "@/lib/trading";
import type { Market, Position } from "@/model";
import { canTrade, useAccount, usePositions } from "@/store/account";
import { NumberField, Segmented } from "@/widgets/order-ticket/fields";
import { EMPTY_EXIT, exitErrors, exitLegs, type ExitDraft } from "./complexOrders";

const isOn = (market: Market) => (p: Position) => p.kind === "perp" && p.venue === market.venue && p.symbol === market.symbol;

/** TP + SL on the linked market's open position in one signing; one fills, the other dies with the position. */
export function OcoExitForm({ id, market }: { id: string; market: Market }) {
  const wallet = useAccount((s) => s.wallet);
  const positions = usePositions().filter(isOn(market));
  const [side, setSide] = useState<Position["side"]>();
  const position = positions.find((p) => p.side === side) ?? positions[0];

  if (!canTrade(wallet)) return <WidgetEmpty message="Connect a trading wallet to set exits" />;
  if (!position) return <WidgetEmpty message={`No open ${market.name} position`} />;
  return (
    <div className="flex flex-col gap-3">
      {positions.length > 1 && (
        <Segmented label="Position" value={position.side} onChange={(v) => setSide(v as Position["side"])} items={positions.map((p) => ({ value: p.side, label: p.side }))} />
      )}
      {/* key: a different position starts from empty legs */}
      <ExitLegsForm key={`${position.venue}:${position.symbol}:${position.side}`} id={id} position={position} market={market} />
    </div>
  );
}

function ExitLegsForm({ id, position, market }: { id: string; position: Position; market: Market }) {
  const decimals = stepDecimals(market.tick, market.decimals);
  const [draft, setDraft] = useState<ExitDraft>(EMPTY_EXIT);
  const [saving, setSaving] = useState(false);
  const errors = exitErrors(position, draft);
  const isTouched = draft.takeProfit !== "" || draft.stopLoss !== "";
  const canSave = !saving && Object.keys(errors).length === 0;
  const price = (n: number | undefined) => (n === undefined ? "—" : formatNumber(n, market.decimals));

  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!canSave) return;
    setSaving(true);
    const saved = await setTpsl(position, exitLegs(draft, decimals));
    setSaving(false);
    if (saved) setDraft(EMPTY_EXIT);
  };

  return (
    <form onSubmit={save} className="flex flex-col gap-3">
      <dl className="grid grid-cols-2 gap-x-4 gap-y-1 rounded-control bg-background/40 p-3">
        <Row label="Position" value={`${position.side} ${formatNumber(position.size, position.size < 1 ? 4 : 2)}`} />
        <Row label="Mark" value={price(position.mark)} />
        <Row label="Current TP" value={price(position.takeProfit)} />
        <Row label="Current SL" value={price(position.stopLoss)} />
      </dl>
      <div className="grid grid-cols-2 gap-2">
        <LegInput id={`${id}-exit-tp`} label="Take profit" decimals={decimals} value={draft.takeProfit} error={isTouched ? errors.takeProfit : undefined} onChange={(takeProfit) => setDraft((d) => ({ ...d, takeProfit }))} />
        <LegInput id={`${id}-exit-sl`} label="Stop loss" decimals={decimals} value={draft.stopLoss} error={isTouched ? errors.stopLoss : undefined} onChange={(stopLoss) => setDraft((d) => ({ ...d, stopLoss }))} />
      </div>
      <p className="text-[11px] text-muted-foreground">Both legs trigger at market and replace any current TP / SL. When one fills, the other is cancelled with the position.</p>
      <Button type="submit" disabled={!canSave} className="h-10 rounded-control font-semibold">
        {saving ? "Setting…" : "Set TP + SL"}
      </Button>
    </form>
  );
}

function LegInput(p: { id: string; label: string; value: string; decimals: number; error?: string; onChange: (v: string) => void }) {
  return (
    <div className="flex flex-col gap-1">
      <NumberField id={p.id} label={p.label} placeholder="Trigger price" decimals={p.decimals} value={p.value} onChange={p.onChange} />
      {p.error ? (
        <p role="alert" className="text-[11px] text-neg">
          {p.error}
        </p>
      ) : null}
    </div>
  );
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="font-mono capitalize tabular-nums">{value}</dd>
    </div>
  );
}
