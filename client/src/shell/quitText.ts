import type { DeadManStatus, VenueTwap } from "@/gen";
import { twapName } from "@/lib/venueTwaps";

/** The quit question: what stops with Desk, and what goes on without it. `running` counts Desk's own algos, strategies, pairs, spot orders and copied wallets. */
export function quitText(running: number, twaps: VenueTwap[], autoCancel?: DeadManStatus): { title: string; description: string; confirmLabel: string } {
  const parts: string[] = [];
  if (running > 0) parts.push("Algos, trailing stops, live strategies and spot orders only work while Desk is open. Quitting pauses them and pulls the algos' resting orders. Spot orders, stop-losses too, wait until you open and unlock Desk again. Copy trading goes on then too, but trades made meanwhile are missed.");
  if (twaps.length > 0) parts.push(`${twaps.map(twapName).join(", ")} on Hyperliquid ${twaps.length === 1 ? "keeps" : "keep"} trading after you quit. Cancel in Algos to stop ${twaps.length === 1 ? "it" : "them"}.`);
  const at = autoCancel?.cancelsAt;
  // set not to stay, Desk turns it off while quitting; asked about nothing else, that has just failed
  if (at && (autoCancel.onQuit || (running === 0 && twaps.length === 0))) {
    const time = new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    parts.push(`Hyperliquid will cancel every order there at ${time}, stop-losses too, because auto-cancel is still on.`);
  } else parts.push("Open positions stay open, and so do stop-losses already set on the venue.");
  return {
    title: running === 0 ? "Quit Desk?" : running === 1 ? "An algo, live strategy, pair, spot order or copied wallet is still at work" : `${running} algos, live strategies, pairs, spot orders or copied wallets are still at work`,
    description: parts.join(" "),
    confirmLabel: running > 0 ? "Pause and quit" : "Quit",
  };
}
