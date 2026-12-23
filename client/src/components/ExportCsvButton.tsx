import { IconTableExport } from "@tabler/icons-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import { tradesCsv } from "@/lib/tradesCsv";
import type { JournalRow } from "@/store/journal";
import { marketById } from "@/store/market";

/** Saves the rows as a CSV file and opens it in Numbers / Excel. */
export function ExportCsvButton({ name, rows }: { name: string; rows: JournalRow[] }) {
  async function open() {
    const stamp = new Date().toISOString().slice(0, 19).replace(/[T:]/g, "-");
    const csv = tradesCsv(rows, (r) => marketById(`${r.venue}:${r.symbol}`)?.name ?? r.symbol);
    try {
      await source.tradesCsvOpen(`${name}-${stamp}`, csv);
    } catch (e) {
      toast.error("Couldn't export the trades", { description: toErrorDto(e).message });
    }
  }
  return (
    <Button variant="ghost" size="xs" disabled={rows.length === 0} onClick={open}>
      <IconTableExport aria-hidden /> Export CSV
    </Button>
  );
}
