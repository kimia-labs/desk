import { useEffect, useMemo, useState } from "react";
import { IconArrowDown, IconArrowUp, IconFolder, IconTableExport } from "@tabler/icons-react";
import { toast } from "sonner";
import type { BtTable, BtTableGroup } from "@/gen";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectTrigger, SelectValue } from "@/components/ui/select";
import { WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import { parseCsv, sortRows } from "../csv";
import { Card } from "./Card";

/** Rows drawn at once; "Show more" adds this many. The spreadsheet has them all. */
const PAGE = 500;
const GROUPS: [BtTableGroup, string][] = [
  ["run", "Results"],
  ["strategy", "From your strategy"],
  ["input", "Market data"],
];
const NUM = /^-?\d+(\.\d+)?(e[-+]?\d+)?$/i;

type Load<T> = { state: "loading" } | { state: "error"; message: string } | { state: "ok"; value: T };

/** Every CSV of the run as a sortable table, each one a click away from Numbers / Excel. */
export function DataTab({ runId }: { runId: string }) {
  const [tables, setTables] = useState<Load<BtTable[]>>({ state: "loading" });
  const [file, setFile] = useState<string | null>(null);
  const [n, setN] = useState(0); // bump to retry

  useEffect(() => {
    let live = true;
    setTables({ state: "loading" });
    source.backtestTables(runId).then(
      (value) => {
        if (!live) return;
        setTables({ state: "ok", value });
        setFile((f) => (f && value.some((t) => t.file === f) ? f : (value[0]?.file ?? null)));
      },
      (e) => live && setTables({ state: "error", message: toErrorDto(e).message }),
    );
    return () => {
      live = false;
    };
  }, [runId, n]);

  if (tables.state === "loading") return <WidgetLoading rows={4} />;
  if (tables.state === "error") return <WidgetError message={`Tables unavailable: ${tables.message}`} onRetry={() => setN((x) => x + 1)} />;
  const table = tables.value.find((t) => t.file === file);
  const hasStrategyTables = tables.value.some((t) => t.group === "strategy");

  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <Select value={file ?? undefined} onValueChange={setFile}>
          <SelectTrigger aria-label="Table" className="min-w-0 flex-1 basis-48">
            <SelectValue placeholder="No tables" />
          </SelectTrigger>
          <SelectContent>
            {GROUPS.map(([group, label]) => {
              const items = tables.value.filter((t) => t.group === group);
              return (
                items.length > 0 && (
                  <SelectGroup key={group}>
                    <SelectLabel>{label}</SelectLabel>
                    {items.map((t) => (
                      <SelectItem key={t.file} value={t.file}>
                        {t.name} <span className="text-faint">· {formatNumber(Number(t.rows), 0)} rows</span>
                      </SelectItem>
                    ))}
                  </SelectGroup>
                )
              );
            })}
          </SelectContent>
        </Select>
        <Button variant="secondary" size="sm" disabled={!table} onClick={() => table && act(() => source.backtestTableOpen(runId, table.file), "Couldn't open the table")}>
          <IconTableExport aria-hidden /> Open in spreadsheet
        </Button>
        <Button variant="ghost" size="sm" onClick={() => act(() => source.backtestReveal(runId), "Couldn't show the run folder")}>
          <IconFolder aria-hidden /> All CSVs
        </Button>
      </div>
      {table ? <TableCard runId={runId} table={table} /> : <p className="text-[13px] text-muted-foreground">This run saved no tables.</p>}
      {!hasStrategyTables && (
        <p className="px-1 text-[12px] text-faint">
          Your own tables: call <code className="font-mono text-muted-foreground">kimia.table("name", df)</code> with a pandas DataFrame, or{" "}
          <code className="font-mono text-muted-foreground">kimia.row("name", col=value)</code> once per bar (
          <code className="font-mono text-muted-foreground">from kimia_bt import kimia</code>).
        </p>
      )}
    </>
  );
}

const act = (fn: () => Promise<void>, what: string) => void fn().catch((e) => toast.error(what, { description: toErrorDto(e).message }));

function TableCard({ runId, table }: { runId: string; table: BtTable }) {
  const [text, setText] = useState<Load<{ csv: string; truncated: boolean }>>({ state: "loading" });
  const [sort, setSort] = useState<{ col: number; desc: boolean } | null>(null);
  const [shown, setShown] = useState(PAGE);
  const [n, setN] = useState(0);

  useEffect(() => {
    let live = true;
    setText({ state: "loading" });
    setSort(null);
    setShown(PAGE);
    source.backtestTable(runId, table.file).then(
      (value) => live && setText({ state: "ok", value }),
      (e) => live && setText({ state: "error", message: toErrorDto(e).message }),
    );
    return () => {
      live = false;
    };
  }, [runId, table.file, n]);

  const parsed = useMemo(() => (text.state === "ok" ? parseCsv(text.value.csv) : null), [text]);
  const rows = useMemo(() => (parsed && sort ? sortRows(parsed.rows, sort.col, sort.desc) : (parsed?.rows ?? [])), [parsed, sort]);

  const total = Number(table.rows);
  const caption = `${formatNumber(total, 0)} rows`;
  if (text.state === "loading") return <Card title={table.name} caption={caption}><WidgetLoading rows={6} /></Card>;
  if (text.state === "error") return <Card title={table.name} caption={caption}><WidgetError message={text.message} onRetry={() => setN((x) => x + 1)} /></Card>;
  const columns = parsed?.columns ?? [];
  const numeric = columns.map((_, c) => rows.slice(0, 50).some((r) => NUM.test(r[c] ?? "")));
  const toggle = (col: number) => setSort((s) => (s?.col !== col ? { col, desc: false } : s.desc ? null : { col, desc: true }));

  return (
    <Card title={table.name} caption={caption}>
      {columns.length === 0 ? (
        <p className="text-[13px] text-muted-foreground">Empty table.</p>
      ) : (
        <div className="max-h-[60vh] overflow-auto rounded-control ring-1 ring-line">
          <table className="w-max min-w-full border-collapse font-mono text-[12px] tabular-nums">
            <thead className="sticky top-0 z-10 bg-panel-2 text-left text-[11px] text-muted-foreground">
              <tr>
                {columns.map((name, c) => (
                  <th key={c} scope="col" aria-sort={sort?.col === c ? (sort.desc ? "descending" : "ascending") : "none"} className={cn("p-0 font-sans font-medium", numeric[c] && "text-right")}>
                    <button type="button" onClick={() => toggle(c)} className={cn("flex w-full items-center gap-1 px-3 py-1.5 whitespace-nowrap outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset", numeric[c] && "justify-end")}>
                      {name || "(index)"}
                      {sort?.col === c && (sort.desc ? <IconArrowDown className="size-3" aria-hidden /> : <IconArrowUp className="size-3" aria-hidden />)}
                    </button>
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.slice(0, shown).map((r, i) => (
                <tr key={i} className="border-t border-line hover:bg-panel-2/60">
                  {columns.map((_, c) => (
                    <td key={c} className={cn("max-w-64 truncate px-3 py-1 whitespace-nowrap", numeric[c] && "text-right")} title={r[c]}>
                      {r[c]}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <div className="flex flex-wrap items-center gap-3 text-[12px] text-faint">
        <span role="status">
          Showing {formatNumber(Math.min(shown, rows.length), 0)} of {formatNumber(total, 0)}
          {text.value.truncated && " · preview cut at 2 MB, open in a spreadsheet for every row"}
          {sort && text.value.truncated && " (sorting covers the preview only)"}
        </span>
        {shown < rows.length && (
          <Button variant="ghost" size="xs" onClick={() => setShown((s) => s + PAGE)}>
            Show {formatNumber(Math.min(PAGE, rows.length - shown), 0)} more
          </Button>
        )}
      </div>
    </Card>
  );
}
