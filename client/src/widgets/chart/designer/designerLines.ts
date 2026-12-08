import type { DesignerDraft, DesignerLevel } from "@/store/ui";
import { POS, WARN } from "../colors";
import type { ChartLine } from "../useChartLines";

// Chart order designer (ui-brief-3 §7): the linked ticket's draft → dotted preview lines, set
// apart from real order lines (dashed / solid) by style and label prefix.

const LINE_PREFIX = "designer:";
const RUNG_PREFIX = `${LINE_PREFIX}rung:`;
/** Every preview label starts with it, so none can match a real order line's (clone filtering). */
const LABEL_PREFIX = "Draft ·";
const RUNG_LABEL = `${LABEL_PREFIX} rung`;
/** Tailwind violet-400: the designer's own colour; rungs at ~35% alpha. */
const DESIGN = "#a78bfa";
const RUNG = "#a78bfa59";

const LEVEL_COLOR: Record<DesignerLevel, string> = { entry: DESIGN, limit: DESIGN, tp: POS, sl: WARN, from: DESIGN, to: DESIGN };
const LEVEL_NAME: Record<Exclude<DesignerLevel, "entry">, string> = { limit: "Limit", tp: "TP", sl: "SL", from: "From", to: "To" };

const levelName = (level: DesignerLevel, isLong: boolean) => (level === "entry" ? (isLong ? "Long" : "Short") : LEVEL_NAME[level]);

export function designerLines(draft: DesignerDraft, price: (n: number) => string): ChartLine[] {
  const rungs = draft.rungs.map(
    (p, i): ChartLine => ({ id: `${RUNG_PREFIX}${i}`, price: p, color: RUNG, label: RUNG_LABEL, draggable: false, lineStyle: "dotted" }),
  );
  const levels = (Object.entries(draft.levels) as [DesignerLevel, number][]).map(
    ([level, p]): ChartLine => ({
      id: `${LINE_PREFIX}${level}`,
      price: p,
      color: LEVEL_COLOR[level],
      label: `${LABEL_PREFIX} ${levelName(level, draft.isLong)} ${price(p)}`,
      draggable: draft.draggable.includes(level),
      lineStyle: "dotted",
    }),
  );
  return [...rungs, ...levels];
}

/** The level a preview line draws; null for rungs and foreign ids. */
export function levelOf(lineId: string): DesignerLevel | null {
  if (!lineId.startsWith(LINE_PREFIX) || lineId.startsWith(RUNG_PREFIX)) return null;
  return lineId.slice(LINE_PREFIX.length) as DesignerLevel;
}

/** "Long 0.5 SOL @ 196.20 · TP 198 · SL 195"; a range reads "190.00 → 188.00". */
export function designerSummary(draft: DesignerDraft, price: (n: number) => string): string {
  const { entry, limit, from, to, tp, sl } = draft.levels;
  const parts = [entry === undefined ? draft.label : `${draft.label} @ ${price(entry)}`];
  if (limit !== undefined) parts.push(`Limit ${price(limit)}`);
  if (from !== undefined && to !== undefined) parts.push(`${price(from)} → ${price(to)}`);
  if (tp !== undefined) parts.push(`TP ${price(tp)}`);
  if (sl !== undefined) parts.push(`SL ${price(sl)}`);
  return parts.join(" · ");
}
