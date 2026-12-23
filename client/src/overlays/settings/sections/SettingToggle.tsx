import type { Icon } from "@tabler/icons-react";
import { Switch } from "@/components/ui/switch";
import { useSettings } from "@/store/settings";
import { SettingRow } from "@/overlays/settings/SettingRow";

type BooleanSetting = "compact" | "colorblind" | "fillSound" | "hideBalances" | "confirmOrders" | "confirmActions";

type Props = { setting: BooleanSetting; icon: Icon; title: string; description: string };

/** Switch row bound to one boolean in useSettings (applies live). */
export function SettingToggle({ setting, icon, title, description }: Props) {
  const isOn = useSettings((s) => s[setting]);
  return (
    <SettingRow icon={icon} title={title} description={description}>
      <Switch checked={isOn} onCheckedChange={(v) => useSettings.getState().set({ [setting]: v })} aria-label={title} />
    </SettingRow>
  );
}
