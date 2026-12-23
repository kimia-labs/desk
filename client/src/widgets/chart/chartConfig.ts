import type { MarketKind, MarketRef } from "@/model";
import type { SavedDrawings } from "./drawings";

export type ChartType = "candles" | "line";
export type SizeUnit = "coin" | "usd";
export type BookPrefs = { grouping: number; unit: SizeUnit };
export type ScalePrefs = { percent: boolean; log: boolean };

export type ChartConfig = {
  market?: MarketRef;
  timeframe: string;
  chartType: ChartType;
  volume: boolean;
  /** ids from indicators.ts: "ema:9", "vwap" */
  indicators: string[];
  drawings?: SavedDrawings;
  /** order book side panel shown */
  bookPanel?: boolean;
  book?: BookPrefs;
  scale?: ScalePrefs;
  /** profit and loss zones, USD on TP/SL labels, trend ribbon */
  zones?: boolean;
};

export type ConfigPatch = Partial<ChartConfig>;

export const DEFAULT_BOOK: BookPrefs = { grouping: 1, unit: "coin" };
export const DEFAULT_SCALE: ScalePrefs = { percent: false, log: false };

export const TIMEFRAMES = [
  { value: "1", label: "1m" },
  { value: "3", label: "3m" },
  { value: "5", label: "5m" },
  { value: "15", label: "15m" },
  { value: "30", label: "30m" },
  { value: "60", label: "1h" },
  { value: "240", label: "4h" },
  { value: "D", label: "1D" },
  { value: "W", label: "1W" },
];

const SPOT_ONLY = "1S";
const SPOT_TIMEFRAMES = [{ value: SPOT_ONLY, label: "1s" }, ...TIMEFRAMES];

export const timeframesFor = (kind: MarketKind) => (kind === "spot" ? SPOT_TIMEFRAMES : TIMEFRAMES);
/** Only spot tokens have 1s candles; a saved 1s shows 1m on other markets. */
export const timeframeFor = (timeframe: string, kind: MarketKind) => (timeframe === SPOT_ONLY && kind !== "spot" ? "1" : timeframe);

export const QUICK_TIMEFRAMES = [SPOT_ONLY, "5", "60", "D"];
