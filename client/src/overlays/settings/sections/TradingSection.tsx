import { useId, useState } from "react";
import { IconAlertTriangle, IconArrowsDiff, IconChecklist, IconFingerprint, IconRuler } from "@tabler/icons-react";
import { Input } from "@/components/ui/input";
import { NumericInput } from "@/components/ui/numeric-input";
import { rangeError } from "@/lib/numericInput";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { LARGE_ORDER_MAX_PCT, LARGE_ORDER_MIN_PCT, MAX_SIZE_PRESETS, SLIPPAGE_RANGE_BPS, parseSizePresets, slippageInRange } from "@/lib/trading";
import type { SecurityMode } from "@/model";
import { useSession } from "@/store/session";
import { useSettings, type SizePresets } from "@/store/settings";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { attempt } from "@/overlays/settings/walletActions";
import { LossLimitRow } from "@/overlays/settings/sections/LossLimitRow";
import { QuickBuyRow } from "@/overlays/settings/sections/QuickBuyRow";
import { HotkeyRows } from "@/overlays/settings/sections/HotkeyRows";
import { SettingToggle } from "@/overlays/settings/sections/SettingToggle";

/** Select values: "every", minutes of idle before lock, or "quit" (locks only when the app quits). */
const EVERY = "every";
const UNTIL_QUIT = "quit";
const toMode = (value: string): SecurityMode =>
  value === EVERY ? { mode: "every_trade" } : { mode: "session", minutes: value === UNTIL_QUIT ? null : Number(value) };
const fromMode = (m: SecurityMode): string => (m.mode === "every_trade" ? EVERY : m.minutes === null ? UNTIL_QUIT : String(m.minutes));

export function TradingSection() {
  return (
    <>
      <TouchIdRow />
      <SettingToggle setting="confirmOrders" icon={IconChecklist} title="Confirm every order" description="Review each order before signing. Off: only a price that looks mistyped, a large order or a far-off stop asks." />
      <SettingToggle setting="confirmActions" icon={IconChecklist} title="Confirm closes and cancels" description="Ask before a close, a reverse, a cancel or a moved stop entry. Panic and removing a stop-loss always ask." />
      <SlippageRow />
      <LargeOrderRow />
      <LossLimitRow />
      <SizePresetsRow />
      <QuickBuyRow />
      <HotkeyRows />
    </>
  );
}

function TouchIdRow() {
  const mode = useSession((s) => s.mode);
  const change = (value: string) => void attempt(() => useSession.getState().setMode(toMode(value)));
  return (
    <SettingRow
      icon={IconFingerprint}
      title="Touch ID for trades"
      description="One Touch ID unlocks trading until you've been idle this long. Withdrawals, approvals and key export always ask."
    >
      <Select value={fromMode(mode)} onValueChange={change}>
        <SelectTrigger className="w-48" aria-label="Touch ID for trades"><SelectValue /></SelectTrigger>
        <SelectContent>
          <SelectItem value="15">Lock after 15 min idle</SelectItem>
          <SelectItem value="30">Lock after 30 min idle</SelectItem>
          <SelectItem value="60">Lock after 1 hour idle</SelectItem>
          <SelectItem value={UNTIL_QUIT}>Lock when I quit</SelectItem>
          <SelectItem value={EVERY}>Ask on every trade</SelectItem>
        </SelectContent>
      </Select>
    </SettingRow>
  );
}

const PRESETS_HINT = `Ticket size buttons, up to ${MAX_SIZE_PRESETS} comma-separated numbers`;

const PRESETS_ERROR = `Up to ${MAX_SIZE_PRESETS} numbers above 0, comma-separated`;

/** Comma-separated preset values; saved on blur / Enter only when every item is valid (invalid stays with its message). */
function SizePresetsRow() {
  const presets = useSettings((s) => s.sizePresets);
  const [draft, setDraft] = useState<string | null>(null);
  const values = draft === null ? null : parseSizePresets(draft);
  const error = draft !== null && values === null ? PRESETS_ERROR : undefined;
  const errorId = useId();
  const commit = () => {
    if (!values) return;
    useSettings.getState().set({ sizePresets: { ...presets, values } });
    setDraft(null);
  };
  const setUnit = (unit: string) => useSettings.getState().set({ sizePresets: { ...presets, unit: unit as SizePresets["unit"] } });
  return (
    <SettingRow
      icon={IconRuler}
      title="Size presets"
      description={
        error ? (
          <span id={errorId} role="alert" className="text-neg">
            {error}
          </span>
        ) : (
          PRESETS_HINT
        )
      }
    >
      <span className="flex items-center gap-1.5">
        <Input
          inputMode="decimal"
          autoComplete="off"
          aria-label="Size presets, comma-separated"
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          value={draft ?? presets.values.join(", ")}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-32 text-right tabular-nums"
        />
        <Select value={presets.unit} onValueChange={setUnit}>
          <SelectTrigger className="w-20" aria-label="Size preset unit"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="usd">USD</SelectItem>
            <SelectItem value="base">Base</SelectItem>
          </SelectContent>
        </Select>
      </span>
    </SettingRow>
  );
}

const SLIPPAGE_RANGE = { min: SLIPPAGE_RANGE_BPS.min / 100, max: SLIPPAGE_RANGE_BPS.max / 100 };
const SLIPPAGE_DECIMALS = 2;

/** One cap for every perp market order; saved on blur / Enter only when in range. */
function SlippageRow() {
  const bps = useSettings((s) => s.maxSlippageBps);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null || rangeError(draft, SLIPPAGE_RANGE)) return;
    if (draft !== "") useSettings.getState().set({ maxSlippageBps: slippageInRange(Number(draft) * 100) });
    setDraft(null);
  };
  return (
    <SettingRow icon={IconArrowsDiff} title="Max slippage" description="Most a perp market order may fill away from the price: ticket, DOM, closes, hotkeys and CLI. Panic uses at least 3%.">
      <span className="relative flex flex-col items-end gap-1">
        <NumericInput
          decimals={SLIPPAGE_DECIMALS}
          {...SLIPPAGE_RANGE}
          aria-label="Max slippage for perp market orders, percent"
          value={draft ?? String(bps / 100)}
          onChange={setDraft}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-20 pr-6 text-right tabular-nums"
        />
        <span aria-hidden className="pointer-events-none absolute top-0 right-2.5 flex h-8 items-center text-[13px] text-muted-foreground">
          %
        </span>
      </span>
    </SettingRow>
  );
}

const LARGE_ORDER_RANGE = { min: LARGE_ORDER_MIN_PCT, max: LARGE_ORDER_MAX_PCT };
const WHOLE_PERCENT = 0;

/** % of available that triggers the review; saved on blur / Enter only when in range (out of range stays with its message). */
function LargeOrderRow() {
  const largeOrderPct = useSettings((s) => s.largeOrderPct);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null || rangeError(draft, LARGE_ORDER_RANGE)) return;
    if (draft !== "") useSettings.getState().set({ largeOrderPct: Number(draft) });
    setDraft(null);
  };
  return (
    <SettingRow icon={IconAlertTriangle} title="Large order warning" description={`Review orders above this % of available. ${LARGE_ORDER_MAX_PCT} turns it off.`}>
      {/* column so the range message sits under the box; % overlays the box's right edge */}
      <span className="relative flex flex-col items-end gap-1">
        <NumericInput
          decimals={WHOLE_PERCENT}
          {...LARGE_ORDER_RANGE}
          aria-label="Large order warning, percent of available balance"
          value={draft ?? String(largeOrderPct)}
          onChange={setDraft}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-20 pr-6 text-right tabular-nums"
        />
        <span aria-hidden className="pointer-events-none absolute top-0 right-2.5 flex h-8 items-center text-[13px] text-muted-foreground">
          %
        </span>
      </span>
    </SettingRow>
  );
}
