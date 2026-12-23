type Rows = [string, string][];

const KEY_ROWS = /^(Est\. liq|Fees?$|Margin req)/;

/** The numbers that stay in sight beside the button, and the rest. */
export const splitKeyRows = (rows: Rows): { key: Rows; rest: Rows } => ({
  key: rows.filter(([name]) => KEY_ROWS.test(name)),
  rest: rows.filter(([name]) => !KEY_ROWS.test(name)),
});

/** Liquidation price, fee and margin in the ticket's pinned foot. */
export function KeyFigures({ rows }: { rows: Rows }) {
  return (
    <dl className="grid grid-cols-3 gap-2">
      {splitKeyRows(rows).key.map(([name, value]) => (
        <div key={name} className="min-w-0 last:text-right" title={`${name} ${value}`}>
          <dt className="truncate text-[11px] text-muted-foreground">{name}</dt>
          <dd className="truncate tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  );
}
