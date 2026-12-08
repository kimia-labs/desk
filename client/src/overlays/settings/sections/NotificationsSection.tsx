import { IconVolume } from "@tabler/icons-react";
import { SettingToggle } from "@/overlays/settings/sections/SettingToggle";

export function NotificationsSection() {
  return <SettingToggle setting="fillSound" icon={IconVolume} title="Fill sound" description="Short beep when an order fills (also the speaker button)" />;
}
