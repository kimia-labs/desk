import { useEffect, useState } from "react";
import { IconBolt, IconPlugConnectedX } from "@tabler/icons-react";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { source } from "@/data/source";
import type { DeadManStatus, PhoenixFee } from "@/gen";
import { usePoll } from "@/lib/usePoll";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { attempt } from "@/overlays/settings/walletActions";
import { useAccount } from "@/store/account";
import { useSession } from "@/store/session";
import { useSettings } from "@/store/settings";

const OFF = "off";
const MINUTES = [5, 15, 30, 60, 120];
const STATUS_POLL_MS = 10_000;

/** What the setting does right now, in one sentence. */
export function autoCancelState(s: DeadManStatus | undefined): string {
  if (!s?.minutes) return "Off.";
  if (s.problem) return `Not working now: ${s.problem}`;
  if (!s.cancelsAt) return "On, waiting to be set: Desk must be unlocked.";
  return `On. Without Desk your orders there go at ${new Date(s.cancelsAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}.`;
}

/** Hyperliquid's dead man's switch. It takes stop-losses too, so the text says so before anything else. */
export function AutoCancelRow() {
  const isLinked = useAccount((s) => Boolean(s.wallet.hyperliquid));
  const { data } = usePoll(() => source.deadManGet(), STATUS_POLL_MS, []);
  const [saved, setSaved] = useState<DeadManStatus>();
  useEffect(() => setSaved(data), [data]);
  const save = async (minutes: number | null, onQuit: boolean) => {
    const { mode, ensureUnlocked } = useSession.getState();
    if (mode.mode === "session" && !(await ensureUnlocked())) return;
    await attempt(async () => setSaved(await source.deadManSet(minutes, onQuit)));
  };
  const minutes = saved?.minutes ?? null;
  const onQuit = saved?.onQuit ?? false;
  if (!isLinked) return null;
  return (
    <SettingRow
      icon={IconPlugConnectedX}
      title="Cancel Hyperliquid orders if Desk stops"
      description={
        <>
          <span className="text-warn">Cancels every order there, stop-losses and take-profits too, so open positions are left without protection.</span> It fires when Desk crashes, or the Mac loses power or internet, for this long. TWAPs run by
          Hyperliquid may go on. Desk turns it off when you lock, sleep or quit. Hyperliquid allows it 10 times a day and only for accounts with enough trading volume. {autoCancelState(saved)}
        </>
      }
    >
      <div className="flex items-center gap-2">
        {minutes !== null && (
          <Label className="text-[12px] whitespace-nowrap text-muted-foreground">
            Also when I quit
            <Switch checked={onQuit} onCheckedChange={(on) => void save(minutes, on)} />
          </Label>
        )}
        <Select value={minutes === null ? OFF : String(minutes)} onValueChange={(v) => void save(v === OFF ? null : Number(v), onQuit)}>
          <SelectTrigger className="w-36" aria-label="Cancel Hyperliquid orders if Desk stops">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={OFF}>Off</SelectItem>
            {MINUTES.map((m) => (
              <SelectItem key={m} value={String(m)}>
                After {m} min
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    </SettingRow>
  );
}

const FEES: { value: PhoenixFee; label: string }[] = [
  { value: "low", label: "Low" },
  { value: "normal", label: "Normal" },
  { value: "high", label: "High" },
];

export function PhoenixFeeRow() {
  const fee = useSettings((s) => s.phoenixFee);
  return (
    <SettingRow icon={IconBolt} title="Phoenix network fee" description="The most an order may pay to get into a Solana block sooner. High helps when the network is busy and costs more SOL.">
      <Select value={fee} onValueChange={(v) => useSettings.getState().set({ phoenixFee: v as PhoenixFee })}>
        <SelectTrigger className="w-36" aria-label="Phoenix network fee">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {FEES.map((f) => (
            <SelectItem key={f.value} value={f.value}>
              {f.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </SettingRow>
  );
}
