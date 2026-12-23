import type { JournalRow } from "@/store/journal";
import { VENUE_LABEL } from "@/model";

const COLUMNS = ["time_utc", "venue", "market", "symbol", "side", "size", "price", "notional_usd", "fee_usd", "realized_pnl_usd", "id", "tx_signature"];

/** Spreadsheets run text starting with these as a formula, and token names come from strangers. */
const FORMULA = /^[=+\-@\t\r]/;

export function cell(value: string | number | undefined): string {
  if (value === undefined) return "";
  if (typeof value === "number") return Number.isFinite(value) ? String(value) : "";
  const text = FORMULA.test(value) ? `'${value}` : value;
  return /[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
}

/** RFC 4180. Unknown values are empty; `nameOf` gives the market's readable name. */
export function tradesCsv(rows: JournalRow[], nameOf: (row: JournalRow) => string): string {
  const lines = rows.map((r) => [new Date(r.at).toISOString(), VENUE_LABEL[r.venue], nameOf(r), r.symbol, r.side, r.size, r.px, r.size * r.px, r.fee, r.pnl ?? undefined, r.id, r.txSig]);
  return [COLUMNS, ...lines].map((line) => `${line.map(cell).join(",")}\r\n`).join("");
}
