import { useState, type FormEvent } from "react";
import { IconBolt } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { NumericInput } from "@/components/ui/numeric-input";
import { formatNumber } from "@/lib/format";
import { MAX_QUICK_BUY_USD } from "@/lib/spotTrade";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { useSettings } from "@/store/settings";

/** Off until an amount is set. Also shown in the settings of each widget that has the button. */
export function QuickBuyRow({ isStacked }: { isStacked?: boolean }) {
  const usd = useSettings((s) => s.quickBuyUsd);
  const [value, setValue] = useState("");
  const isValid = Number(value) >= 1 && Number(value) <= MAX_QUICK_BUY_USD;
  const set = (quickBuyUsd: number | null) => {
    useSettings.getState().set({ quickBuyUsd });
    setValue("");
  };
  const save = (e: FormEvent) => {
    e.preventDefault();
    if (isValid) set(Number(value));
  };
  return (
    <SettingRow
      icon={IconBolt}
      isStacked={isStacked}
      title="Quick buy"
      description={`One-click buy button on Launch feed, Trending and Graduation radar rows. Buys at once with USDC, no review, using the spot ticket's slippage and priority fee. Tokens with freeze authority on or that can't be sold are blocked. ${usd === null ? "Off." : `On: $${formatNumber(usd, 0)} per click.`}`}
    >
      <form onSubmit={save} className="flex items-center gap-1.5">
        <NumericInput aria-label="Quick buy amount in USD" decimals={0} min={1} max={MAX_QUICK_BUY_USD} placeholder={usd === null ? "USD" : String(usd)} value={value} onChange={setValue} className="h-8 w-24" />
        <Button type="submit" size="sm" variant="secondary" disabled={!isValid}>
          {usd === null ? "Turn on" : "Set"}
        </Button>
        {usd !== null && (
          <Button type="button" size="sm" variant="ghost" onClick={() => set(null)}>
            Off
          </Button>
        )}
      </form>
    </SettingRow>
  );
}
