import type { Market, MarketRef } from "@/model";
import { minOrder } from "./actions";

export type Grouping = 1 | 2 | 5 | 10 | 25 | 100;

/** Order size = lots × multiplier; `multiplier` = base units per lot. */
export type LotSize = { lots: number; multiplier: number };

export type DomConfig = {
  market: MarketRef;
  grouping: Grouping;
  autoCenter: boolean;
  /** asks on the left, bids on the right */
  flip: boolean;
  /** by market id: 1 lot of SOL is not 1 lot of BTC */
  sizes: Record<string, LotSize>;
  post: boolean;
  reduce: boolean;
};

export const GROUPINGS: Grouping[] = [1, 2, 5, 10, 25, 100];

export const DEFAULT_DOM_CONFIG: DomConfig = {
  market: { symbol: "SOL", venue: "phoenix" },
  grouping: 1,
  autoCenter: true,
  flip: false,
  sizes: {},
  post: false,
  reduce: false,
};

/** Boards saved before the click-trader lack the newer fields. */
export const withDefaults = (config: Partial<DomConfig>): DomConfig => ({ ...DEFAULT_DOM_CONFIG, ...config });

/** Until the trader sets one, a lot is the smallest size the market takes, never a whole coin. */
export const lotsFor = (config: DomConfig, market: Market): LotSize => config.sizes[market.id] ?? { lots: 1, multiplier: minOrder(market) };
