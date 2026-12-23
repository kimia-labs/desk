import { IconPlugConnectedX } from "@tabler/icons-react";
import { useMarket } from "@/store/market";

/** Trading goes on without the server; this says what is different meanwhile. */
export function ServerDownBanner() {
  const isDown = useMarket((s) => s.serverDown);
  if (!isDown) return null;
  return (
    <div role="status" className="mx-2 mb-2 flex items-center gap-3 rounded-window bg-panel-2/60 px-3 py-2 text-[12px]">
      <IconPlugConnectedX aria-hidden className="h-4 w-4 shrink-0 text-warn" />
      <span className="flex-1 truncate">Desk server unreachable. Prices now come straight from the venues; token data is paused. Reconnecting…</span>
    </div>
  );
}
