import { useState } from "react";
import { toast } from "sonner";
import { IconAlertTriangle, IconChecklist, IconFingerprint, IconRuler } from "@tabler/icons-react";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { LARGE_ORDER_MAX_PCT, LARGE_ORDER_MIN_PCT, MAX_SIZE_PRESETS, parseSizePresets } from "@/lib/trading";
import type { SecurityMode } from "@/model";
import { useSession } from "@/store/session";
import { useSettings, type SizePresets } from "@/store/settings";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { attempt } from "@/overlays/settings/walletActions";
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
      <SettingToggle setting="confirmOrders" icon={IconChecklist} title="Confirm every order" description="Review each order before signing" />
      <LargeOrderRow />
      <SizePresetsRow />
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

/** Comma-separated preset values; typed freely, validated on blur (invalid reverts). */
function SizePresetsRow() {
  const presets = useSettings((s) => s.sizePresets);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null) return;
    const values = parseSizePresets(draft);
    if (values) useSettings.getState().set({ sizePresets: { ...presets, values } });
    else toast.error(`Size presets: ${PRESETS_HINT.toLowerCase()}, each above 0`);
    setDraft(null);
  };
  const setUnit = (unit: string) => useSettings.getState().set({ sizePresets: { ...presets, unit: unit as SizePresets["unit"] } });
  return (
    <SettingRow icon={IconRuler} title="Size presets" description={PRESETS_HINT}>
      <span className="flex items-center gap-1.5">
        <Input
          inputMode="decimal"
          aria-label="Size presets, comma-separated"
          value={draft ?? presets.values.join(", ")}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-32 text-right font-mono tabular-nums"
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

/** % of available that triggers the review; typed freely, clamped on blur. */
function LargeOrderRow() {
  const largeOrderPct = useSettings((s) => s.largeOrderPct);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    const typed = Number(draft);
    if (draft !== null && draft.trim() !== "" && Number.isFinite(typed)) {
      useSettings.getState().set({ largeOrderPct: Math.round(Math.min(LARGE_ORDER_MAX_PCT, Math.max(LARGE_ORDER_MIN_PCT, typed))) });
    }
    setDraft(null);
  };
  return (
    <SettingRow icon={IconAlertTriangle} title="Large order warning" description={`Review orders above this % of available. ${LARGE_ORDER_MAX_PCT} turns it off.`}>
      <span className="flex items-center gap-1.5">
        <Input
          inputMode="numeric"
          aria-label="Large order warning, percent of available balance"
          value={draft ?? String(largeOrderPct)}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-16 text-right font-mono tabular-nums"
        />
        <span className="text-[13px] text-muted-foreground">%</span>
      </span>
    </SettingRow>
  );
}
