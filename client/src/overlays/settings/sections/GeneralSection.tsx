import { IconEyeOff, IconSchool, IconSearch } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { UpdateRow } from "@/overlays/settings/sections/UpdateRow";
import { SettingToggle } from "@/overlays/settings/sections/SettingToggle";

const openCommandPalette = () => useUi.getState().set({ settingsOpen: false, commandOpen: true });

export function GeneralSection() {
  return (
    <>
      <SettingToggle setting="hideBalances" icon={IconEyeOff} title="Hide balances" description="Mask equity and PnL in the top bar (also in the More menu)" />
      <SettingRow icon={IconSearch} title="Command palette" description="Jump to a market, add a widget, switch board. ⌘K anywhere.">
        <Button variant="secondary" size="sm" onClick={openCommandPalette}>Open</Button>
      </SettingRow>
      <SettingRow icon={IconSchool} title="Onboarding" description="Walk through wallet and venue setup again">
        <Button variant="secondary" size="sm" onClick={() => useSettings.getState().set({ onboarded: false })}>Show again</Button>
      </SettingRow>
      <UpdateRow />
    </>
  );
}
