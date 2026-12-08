import type { MarketRef } from "@/model";

export type Grouping = 1 | 2 | 5 | 10 | 25 | 100;

export type DomConfig = {
  market: MarketRef;
  grouping: Grouping;
  autoCenter: boolean;
  /** asks on the left, bids on the right */
  flip: boolean;
  lots: number;
  /** base units per lot */
  multiplier: number;
  post: boolean;
  reduce: boolean;
};

export const GROUPINGS: Grouping[] = [1, 2, 5, 10, 25, 100];

export const DEFAULT_DOM_CONFIG: DomConfig = {
  market: { symbol: "SOL", venue: "phoenix" },
  grouping: 1,
  autoCenter: true,
  flip: false,
  lots: 1,
  multiplier: 1,
  post: false,
  reduce: false,
};

/** Boards saved before the click-trader lack the newer fields. */
export const withDefaults = (config: Partial<DomConfig>): DomConfig => ({ ...DEFAULT_DOM_CONFIG, ...config });
