/** RFC 4180 CSV → header + rows (quoted fields may hold commas, quotes `""` and newlines). */
export function parseCsv(text: string): { columns: string[]; rows: string[][] } {
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let quoted = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (c === '"' && text[i + 1] === '"') (field += '"'), i++;
      else if (c === '"') quoted = false;
      else field += c;
    } else if (c === '"') quoted = true;
    else if (c === ",") row.push(field), (field = "");
    else if (c === "\n" || c === "\r") {
      if (c === "\r" && text[i + 1] === "\n") i++;
      row.push(field), rows.push(row), (row = []), (field = "");
    } else field += c;
  }
  if (field || row.length) row.push(field), rows.push(row);
  const [columns = [], ...body] = rows;
  return { columns, rows: body };
}

const NUM = /^-?\d+(\.\d+)?(e[-+]?\d+)?$/i;

/** Rows sorted by one column: numbers numerically, blanks last, the rest as text. Stable. */
export function sortRows(rows: string[][], col: number, desc: boolean): string[][] {
  const key = (v: string) => (v === "" ? null : NUM.test(v) ? Number(v) : v);
  return rows
    .map((r, i) => [r, i] as const)
    .sort(([a, ia], [b, ib]) => {
      const x = key(a[col] ?? ""), y = key(b[col] ?? "");
      if (x === null || y === null) return x === y ? ia - ib : x === null ? 1 : -1;
      const cmp = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y));
      return (desc ? -cmp : cmp) || ia - ib;
    })
    .map(([r]) => r);
}
