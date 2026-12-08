export type NumericRules = {
  /** digits allowed after the point; 0 = whole numbers only */
  decimals?: number;
  allowNegative?: boolean;
};

const DEFAULT_DECIMALS = 8;
const THOUSANDS_GROUP = /,\d{3}$/;

/**
 * Commas never vanish silently ("0,5" must not become 5):
 * - with a "." present, commas are thousands separators ("1,000.50" → "1000.50");
 * - several commas and no ".", thousands too ("1,000,000");
 * - one comma and no ".", a decimal comma ("0,5" → "0.5"), unless it reads as thousands
 *   ("1,000" is ambiguous → rejected).
 */
function normalizeSeparators(raw: string): string | null {
  const text = raw.replace(/\s/g, "");
  const commas = text.split(",").length - 1;
  if (commas === 0) return text;
  if (text.includes(".")) return text.indexOf(",") < text.indexOf(".") ? text.replaceAll(",", "") : null;
  if (commas > 1) return text.replaceAll(",", "");
  return THOUSANDS_GROUP.test(text) ? null : text.replace(",", ".");
}

/**
 * Cleans typed or pasted text into a (possibly partial) number string, or null to reject it.
 * Extra decimals are cut, never rounded. Partial input like "", "0." or "-" stays valid so the
 * user can keep typing.
 */
export function cleanNumeric(raw: string, { decimals = DEFAULT_DECIMALS, allowNegative = false }: NumericRules = {}): string | null {
  const text = normalizeSeparators(raw);
  if (text === null) return null;
  const shape = allowNegative ? /^-?\d*(\.\d*)?$/ : /^\d*(\.\d*)?$/;
  if (!shape.test(text)) return null;

  const [whole, fraction] = text.split(".");
  if (fraction === undefined) return text;
  if (decimals === 0) return null;
  const leading = whole === "" || whole === "-" ? `${whole}0` : whole;
  return `${leading}.${fraction.slice(0, decimals)}`;
}

/** Range problem for a complete value, or undefined when it's fine (empty counts as fine: callers own "required"). */
export function rangeError(value: string, { min, max }: { min?: number; max?: number }): string | undefined {
  if (value === "" || value === "-" || value.endsWith(".")) return undefined;
  const n = Number(value);
  if (min !== undefined && n < min) return `Must be at least ${min}`;
  if (max !== undefined && n > max) return `Must be at most ${max}`;
  return undefined;
}
