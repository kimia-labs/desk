import { useState } from "react";
import { IconMessageCode } from "@tabler/icons-react";
import { Switch } from "@/components/ui/switch";
import { source } from "@/data/source";
import type { TelegramStatus } from "@/gen";
import type { SecurityMode } from "@/model";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { attempt } from "@/overlays/settings/walletActions";
import { usePoll } from "@/lib/usePoll";
import { useSession } from "@/store/session";

const CHECK_MS = 5_000;

/** When commands can't act with these security settings. */
export function commandLimits(mode: SecurityMode): string {
  if (mode.mode === "every_trade") return "Desk is set to ask on every trade, so it will refuse all but /positions and /help. Change it in Settings, Trading.";
  const lock = mode.minutes === null ? "" : ` Desk locks after ${mode.minutes} min without use. To close from your phone any time, pick Lock when I quit in Settings, Trading.`;
  return `They work only while Desk is open and unlocked and the Mac is awake.${lock}`;
}

/** Exits from the connected chat. Rust listens; the window only holds the switch. */
export function TelegramCommandsRow({ chat }: { chat: string }) {
  const [changed, setChanged] = useState<TelegramStatus | null>(null);
  const { data } = usePoll(source.telegramGet, CHECK_MS, [chat, changed]);
  const status = data ?? changed;
  const mode = useSession((s) => s.mode);
  return (
    <SettingRow
      icon={IconMessageCode}
      title="Telegram commands"
      description={
        <>
          Lets {chat} send /positions, /close, /cancel and /panic. They only close and cancel, never open, and each needs a second tap within 60 seconds. Anyone who holds your unlocked phone can use them. {commandLimits(mode)}
          {status?.commands && status.problem && <span className="block text-warn">Commands don't arrive right now: {status.problem}</span>}
        </>
      }
    >
      <Switch checked={status?.commands ?? false} disabled={!status} onCheckedChange={(on) => void attempt(async () => setChanged(await source.telegramCommandsSet(on)))} aria-label="Telegram commands" />
    </SettingRow>
  );
}
