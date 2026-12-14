import { WidgetEmpty } from "@/board/WidgetStates";
import type { Market } from "@/model";

// Placeholder for slice #71: the order ticket hands every spot market to this Jupiter swap ticket.
export function SpotTicket(_: { id: string; market: Market }) {
  return <WidgetEmpty message="Spot swaps coming soon (#71)." />;
}
