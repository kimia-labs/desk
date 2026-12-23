import { useEffect, useMemo } from "react";
import { create } from "zustand";
import { source, toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { VENUE_LABEL, type Fill, type Venue } from "@/model";
import { useAccount } from "@/store/account";

/**
 * Venues with a fills source, and the most fills each one answers with.
 * shortcut: latest page only, page through with the venues' cursors when longer history is needed
 */
export const FILL_LIMIT: Partial<Record<Venue, number>> = { pacifica: 100, phoenix: 100, hyperliquid: 2_000 };
export const FILL_VENUES = Object.keys(FILL_LIMIT) as Venue[];
export const FILL_LIMIT_NOTE = `Latest fills only: ${FILL_VENUES.map((v) => `${VENUE_LABEL[v]} ${formatNumber(FILL_LIMIT[v]!, 0)}`).join(", ")}.`;
const POLL_MS = 30_000;

type FillsByVenue = Partial<Record<Venue, Fill[]>>;
type FillsState = { byVenue: FillsByVenue; failed: { venue: Venue; message: string }[] };

const EMPTY: FillsState = { byVenue: {}, failed: [] };
/** One copy for every widget that shows fills. */
const useStore = create<FillsState & { owner: string }>()(() => ({ ...EMPTY, owner: "" }));

/**
 * PnL after the fill's fee, the same for every venue. Pacifica's `pnl` already is; Hyperliquid's
 * `closedPnl` and Phoenix's `realizedPnl` are before fees (checked on public accounts, Dec 2026).
 */
export const afterFee = (f: Fill): Fill => (f.pnlUsd == null || f.venue === "pacifica" ? f : { ...f, pnlUsd: f.pnlUsd - f.feeUsd });

/** Each venue on its own: a failed one keeps its last good fills and is named, the rest update. */
export async function fetchFills(fetch: (venue: Venue) => Promise<Fill[]>, last: FillsByVenue): Promise<FillsState> {
  const byVenue = { ...last };
  const failed: FillsState["failed"] = [];
  await Promise.all(
    FILL_VENUES.map(async (venue) => {
      try {
        byVenue[venue] = (await fetch(venue)).map(afterFee);
      } catch (e) {
        const err = toErrorDto(e);
        // no account there yet, so no fills
        if (err.kind === "not_onboarded") byVenue[venue] = [];
        else failed.push({ venue, message: err.message });
      }
    }),
  );
  return { byVenue, failed };
}

const currentOwner = () => {
  const { pubkey, hyperliquid } = useAccount.getState().wallet;
  return `${pubkey}:${hyperliquid}`;
};
let loadingFor: string | undefined;

async function load() {
  const owner = currentOwner();
  if (loadingFor === owner) return;
  loadingFor = owner;
  const held = useStore.getState();
  const next = await fetchFills((v) => source.fills(v), held.owner === owner ? held.byVenue : {});
  if (loadingFor === owner) loadingFor = undefined;
  if (currentOwner() === owner) useStore.setState({ ...next, owner });
}

/** Own fills across FILL_VENUES, newest first, polled. Undefined until one venue answered. */
export function useFills() {
  const owner = useAccount((s) => `${s.wallet.pubkey}:${s.wallet.hyperliquid}`);
  const held = useStore();
  const { byVenue, failed } = held.owner === owner ? held : EMPTY;
  useEffect(() => {
    void load();
    const t = setInterval(load, POLL_MS);
    return () => clearInterval(t);
  }, [owner]);
  return useMemo(() => {
    const loaded = Object.keys(byVenue) as Venue[];
    return {
      fills: loaded.length ? Object.values(byVenue).flat().sort((a, b) => b.at - a.at) : undefined,
      loaded,
      failed,
      error: failed.length ? failed.map((f) => `${VENUE_LABEL[f.venue]} fills unavailable: ${f.message}`).join(". ") : undefined,
      load,
    };
  }, [byVenue, failed]);
}

/** Venues whose fill page is full and starts after `since`: older trades of the period are missing. */
export const cutShort = (fills: Fill[], since: number): Venue[] =>
  FILL_VENUES.filter((v) => {
    const own = fills.filter((f) => f.venue === v);
    return own.length >= FILL_LIMIT[v]! && own.every((f) => f.at > since);
  });
