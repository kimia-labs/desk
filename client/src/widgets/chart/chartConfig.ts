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
  indicators: string[];
  drawings?: SavedDrawings;
  /** order book side panel shown */
  bookPanel?: boolean;
  book?: BookPrefs;
  scale?: ScalePrefs;
};

export type ConfigPatch = Partial<ChartConfig>;

export const DEFAULT_BOOK: BookPrefs = { grouping: 1, unit: "coin" };
export const DEFAULT_SCALE: ScalePrefs = { percent: false, log: false };

export const TIMEFRAMES = [
  { value: "1", label: "1m" },
  { value: "5", label: "5m" },
  { value: "15", label: "15m" },
  { value: "60", label: "1h" },
  { value: "240", label: "4h" },
  { value: "D", label: "1D" },
];

const SPOT_ONLY = "1S";
const SPOT_TIMEFRAMES = [{ value: SPOT_ONLY, label: "1s" }, ...TIMEFRAMES];

export const timeframesFor = (kind: MarketKind) => (kind === "spot" ? SPOT_TIMEFRAMES : TIMEFRAMES);
/** Only spot tokens have 1s candles; a saved 1s shows 1m on other markets. */
export const timeframeFor = (timeframe: string, kind: MarketKind) => (timeframe === SPOT_ONLY && kind !== "spot" ? "1" : timeframe);

export const QUICK_TIMEFRAMES = [SPOT_ONLY, "5", "60", "D"];

export const INDICATORS = [
  { id: "ema20", label: "EMA 20", type: "moving-average", inputs: { maType: "EMA", length: 20 } },
  { id: "sma50", label: "SMA 50", type: "moving-average", inputs: { maType: "SMA", length: 50 } },
  { id: "bollinger", label: "Bollinger Bands", type: "bollinger-bands" },
  { id: "vwap", label: "VWAP", type: "vwap" },
  { id: "rsi", label: "RSI", type: "rsi" },
  { id: "macd", label: "MACD", type: "macd" },
];
