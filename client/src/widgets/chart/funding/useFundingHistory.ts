import { useEffect, useState } from "react";
import type { FundingRate } from "@/gen";
import type { Market } from "@/model";
import { source, toErrorDto } from "@/data/source";

export type FundingState =
  | { status: "loading" }
  | { status: "unavailable" }
  | { status: "error"; message: string }
  | { status: "ok"; points: FundingRate[] };

const WINDOW_MS = 7 * 24 * 3600_000;

/** Last 7 days of funding for `market`. A venue rejection (`kind: "rejected"`) reads as unavailable. */
export function useFundingHistory(market: Market): FundingState {
  const [state, setState] = useState<FundingState>({ status: "loading" });
  useEffect(() => {
    let alive = true;
    setState({ status: "loading" });
    const to = Date.now();
    source
      .fundingHistory(market.venue, market.symbol, to - WINDOW_MS, to)
      .then((points) => alive && setState({ status: "ok", points }))
      .catch((e: unknown) => {
        if (!alive) return;
        const dto = toErrorDto(e);
        setState(dto.kind === "rejected" ? { status: "unavailable" } : { status: "error", message: dto.message });
      });
    return () => {
      alive = false;
    };
  }, [market.venue, market.symbol]);
  return state;
}
