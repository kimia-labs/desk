import { IconContrast, IconLayoutRows } from "@tabler/icons-react";
import { SettingToggle } from "@/overlays/settings/sections/SettingToggle";

export function AppearanceSection() {
  return (
    <>
      <SettingToggle setting="compact" icon={IconLayoutRows} title="Compact density" description="Tighter rows and widget headers" />
      <SettingToggle setting="colorblind" icon={IconContrast} title="Colorblind palette" description="Blue / orange instead of green / red" />
    </>
  );
}
