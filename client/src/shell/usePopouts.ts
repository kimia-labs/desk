import { useEffect } from "react";
import { toast } from "sonner";
import { toErrorDto } from "@/data/source";
import { onWidgetClosed, openWidgetWindow } from "@/lib/windows";
import { useBoards } from "@/store/boards";
import { REGISTRY } from "@/widgets/registry";

/** Windows asked for and not closed since: a second ask would reload one in the browser preview. */
const asked = new Set<string>();

async function open(id: string) {
  const entry = useBoards.getState().popped.find((p) => p.widget.id === id);
  if (!entry || asked.has(id)) return;
  asked.add(id);
  const title = REGISTRY[entry.widget.type]?.title ?? "Widget";
  try {
    await openWidgetWindow(id, title, entry.frame);
  } catch (e) {
    asked.delete(id);
    useBoards.getState().putBack(id);
    toast.error(`${title} stays on the board: ${toErrorDto(e).message}`);
  }
}

/** Main window: a window per popped-out widget, now and at launch; closing one puts its widget back. */
export function usePopouts() {
  const ids = useBoards((s) => s.popped.map((p) => p.widget.id).join(","));
  useEffect(
    () =>
      onWidgetClosed((id) => {
        asked.delete(id);
        useBoards.getState().putBack(id);
      }),
    [],
  );
  useEffect(() => ids.split(",").forEach((id) => void open(id)), [ids]);
}
