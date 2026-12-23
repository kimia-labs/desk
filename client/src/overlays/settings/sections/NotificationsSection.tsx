import { useEffect, useState, type FormEvent } from "react";
import { IconBell, IconBrandTelegram, IconVolume } from "@tabler/icons-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { PasswordInput } from "@/components/PasswordInput";
import { source, toErrorDto } from "@/data/source";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { SettingToggle } from "@/overlays/settings/sections/SettingToggle";
import { TelegramCommandsRow } from "@/overlays/settings/sections/TelegramCommandsRow";
import { attempt } from "@/overlays/settings/walletActions";

export function NotificationsSection() {
  return (
    <>
      <SettingToggle setting="fillSound" icon={IconVolume} title="Fill sound" description="Short beep when an order fills (also the speaker button)" />
      <SettingRow icon={IconBell} title="Mac notifications" description="Alerts from the Alerts widget, a stopped algo and the daily loss limit, on any board while Desk is open.">
        <Button size="sm" variant="secondary" onClick={() => void sendTest()}>
          Send test
        </Button>
      </SettingRow>
      <TelegramRow />
    </>
  );
}

const sendTest = () =>
  source.alertSend("Test alert from Desk").then(
    () => toast.success("Test alert sent"),
    (e: unknown) => toast.error(toErrorDto(e).message),
  );

function TelegramRow() {
  const [chat, setChat] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const [isBusy, setBusy] = useState(false);
  useEffect(() => void source.telegramGet().then((s) => setChat(s.chat ?? null), () => {}), []);

  const connect = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    await attempt(async () => {
      setChat((await source.telegramConnect(token)).chat ?? null);
      setToken("");
    });
    setBusy(false);
  };

  if (chat !== null) {
    return (
      <>
        <SettingRow icon={IconBrandTelegram} title="Telegram" description={`Alerts also go to ${chat}, for as long as Desk is open on this Mac.`}>
          <Button size="sm" variant="ghost" onClick={() => void attempt(async () => setChat((await source.telegramDisconnect()).chat ?? null))}>
            Disconnect
          </Button>
        </SettingRow>
        <TelegramCommandsRow chat={chat} />
      </>
    );
  }
  return (
    <SettingRow
      icon={IconBrandTelegram}
      title="Telegram"
      description="Get alerts on your phone. Create a bot with @BotFather, open it and press Start, then paste its token here. The token stays on this Mac."
      isStacked
    >
      <form onSubmit={connect} className="flex items-center gap-1.5">
        <div className="w-72">
          <PasswordInput aria-label="Telegram bot token" placeholder="Bot token" autoComplete="off" value={token} onChange={(e) => setToken(e.target.value)} />
        </div>
        <Button type="submit" size="sm" variant="secondary" disabled={isBusy || token.trim() === ""}>
          {isBusy ? "Connecting…" : "Connect"}
        </Button>
      </form>
    </SettingRow>
  );
}
