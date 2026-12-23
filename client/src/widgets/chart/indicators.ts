/** One number the user can change; `key` is the chart library's input name. */
type Field = { key: string; label: string; initial: number; max: number; decimals: number };
type Kind = { label: string; type: string; fixed?: Record<string, string>; fields: Field[] };

const length = (key: string, label: string, initial: number): Field => ({ key, label, initial, max: 5000, decimals: 0 });

export const INDICATOR_KINDS: Record<string, Kind> = {
  ema: { label: "EMA", type: "moving-average", fixed: { maType: "EMA" }, fields: [length("length", "Length", 20)] },
  sma: { label: "SMA", type: "moving-average", fixed: { maType: "SMA" }, fields: [length("length", "Length", 50)] },
  bollinger: { label: "Bollinger", type: "bollinger-bands", fields: [length("length", "Length", 20), { key: "mult", label: "Width", initial: 2, max: 50, decimals: 1 }] },
  vwap: { label: "VWAP", type: "vwap", fields: [] },
  rsi: { label: "RSI", type: "rsi", fields: [length("length", "Length", 14)] },
  macd: { label: "MACD", type: "macd", fields: [length("fastLength", "Fast", 12), length("slowLength", "Slow", 26), { ...length("signalLength", "Signal", 9), max: 500 }] },
};

/** Averages of one chart get different colours. */
const MA_COLOURS = ["#5eead4", "#f5a524", "#c792ea", "#8ab4ff", "#ff8fab"];
/** Ids saved before the settings were editable. */
const OLD_IDS: Record<string, string> = { ema20: "ema:20", sma50: "sma:50" };

export type Indicator = { kind: string; values: number[] };

export const newIndicator = (kind: string): Indicator => ({ kind, values: INDICATOR_KINDS[kind].fields.map((f) => f.initial) });

/** Saved id: "ema:9", "macd:12:26:9", "vwap". */
export const indicatorId = (i: Indicator) => [i.kind, ...i.values].join(":");

export const isValidValue = (field: Field, n: number) => n > 0 && n <= field.max && (field.decimals > 0 || Number.isInteger(n));

/** null for an unknown id; a missing or broken number falls back to its default. */
export function parseIndicator(id: string): Indicator | null {
  const [kind, ...raw] = (Object.hasOwn(OLD_IDS, id) ? OLD_IDS[id] : id).split(":");
  if (!Object.hasOwn(INDICATOR_KINDS, kind)) return null;
  return { kind, values: INDICATOR_KINDS[kind].fields.map((f, i) => (isValidValue(f, Number(raw[i])) ? Number(raw[i]) : f.initial)) };
}

export const parseIndicators = (ids: string[]) => ids.flatMap((id) => parseIndicator(id) ?? []);

/** What the chart library needs to draw them. */
export function chartIndicators(ids: string[]): { type: string; inputs: Record<string, string | number> }[] {
  let averages = 0;
  return parseIndicators(ids).map(({ kind, values }) => {
    const { type, fixed, fields } = INDICATOR_KINDS[kind];
    const colour: Record<string, string> = type === "moving-average" ? { color: MA_COLOURS[averages++ % MA_COLOURS.length] } : {};
    return { type, inputs: { ...fixed, ...colour, ...Object.fromEntries(fields.map((f, i) => [f.key, values[i]])) } };
  });
}
