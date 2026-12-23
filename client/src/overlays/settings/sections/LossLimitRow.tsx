import { useEffect, useState, type FormEvent } from "react";
import { IconHandStop } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { Switch } from "@/components/ui/switch";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { attempt } from "@/overlays/settings/walletActions";
import { formatUsd } from "@/lib/format";
import { VENUE_LABEL } from "@/model";
import { refreshLossLimit, setLossLimit, useLossLimit } from "@/store/lossLimit";

export function LossLimitRow() {
  const status = useLossLimit((s) => s.status);
  const [value, setValue] = useState("");
  useEffect(() => void refreshLossLimit().catch(() => {}), []);

  const limit = status?.limitUsd ?? null;
  const isLocked = status?.locked ?? false;
  const flatten = status?.flatten ?? false;
  const isLost = status?.unreadable ?? false;
  const save = (e: FormEvent) => {
    e.preventDefault();
    if (Number(value) > 0) void attempt(async () => (await setLossLimit(Number(value), flatten), setValue("")));
  };
  const unread = status?.unread.length ? ` Couldn't read ${status.unread.map((v) => VENUE_LABEL[v]).join(", ")} on the last check.` : "";
  const since = status?.countedSince ? ` Open positions counted since ${new Date(status.countedSince).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}: Desk was closed at 00:00 UTC, so this can be off.` : "";
  const state = isLocked
    ? `Reached today (${formatUsd(status!.pnlUsd)}). It can be changed after 00:00 UTC.${since}`
    : limit !== null
      ? `Today: ${formatUsd(status!.pnlUsd)} of −${formatUsd(limit)}.${since}${unread}`
      : isLost
        ? "The saved limit could not be read: opening trades wait until you set it again or turn it off."
        : "Off.";

  return (
    <SettingRow
      icon={IconHandStop}
      title="Daily loss limit"
      description={`Once perps lose this much in a day (UTC), only closing trades go through, opening algos pause and resting orders are cancelled. ${state}`}
    >
      <form onSubmit={save} className="flex items-center gap-1.5">
        {limit !== null && (
          <Label className="mr-2 text-[12px] whitespace-nowrap text-muted-foreground">
            Also close everything
            <Switch checked={flatten} disabled={isLocked} onCheckedChange={(on) => void attempt(() => setLossLimit(limit, on))} />
          </Label>
        )}
        <NumericInput aria-label="Daily loss limit in USD" placeholder={limit === null ? "USD" : String(limit)} value={value} onChange={setValue} disabled={isLocked} className="h-8 w-24" />
        <Button type="submit" size="sm" variant="secondary" disabled={isLocked || !(Number(value) > 0)}>
          Set
        </Button>
        {(limit !== null || isLost) && (
          <Button type="button" size="sm" variant="ghost" disabled={isLocked} onClick={() => void attempt(() => setLossLimit(null, flatten))}>
            Off
          </Button>
        )}
      </form>
    </SettingRow>
  );
}
