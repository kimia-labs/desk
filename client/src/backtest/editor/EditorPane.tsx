import { useEffect, useMemo } from "react";
import { IconBrandVscode } from "@tabler/icons-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { WidgetEmpty } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import { cn } from "@/lib/utils";
import { isDirty, onExternalChange, save, setCode, useBacktest } from "../useBacktest";
import { Editor } from "./Editor";
import { useLsp } from "./lsp";
import { RunBar } from "./RunBar";
import { StrategyMenu } from "./StrategyMenu";

/** Left column: strategy picker, save state, editor, run form. */
export function EditorPane() {
  const name = useBacktest((s) => s.name);
  const code = useBacktest((s) => s.code);
  const dirty = useBacktest(isDirty);
  const jump = useBacktest((s) => s.jump);
  const listError = useBacktest((s) => s.listError);
  const errorLine = useBacktest((s) => {
    const sum = s.shown?.summary;
    return sum?.status === "failed" && sum.spec.strategy === s.name ? sum.error?.line : undefined;
  });

  useExternalWatch(name);
  const lsp = useLsp();
  const lspExtension = useMemo(() => (lsp && name ? lsp.client.plugin(`${lsp.root}/${name}.py`, "python") : undefined), [lsp, name]);

  const openExternal = () =>
    name && source.strategyOpenExternal(name, "Visual Studio Code").catch((e) => toast.error(`Open in VS Code: ${toErrorDto(e).message}`));

  return (
    <section aria-label="Strategy editor" className="flex min-h-0 min-w-0 flex-col overflow-hidden rounded-window bg-surface">
      <header className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-2">
        <StrategyMenu />
        {name && (
          <button
            type="button"
            onClick={() => void save({ andRun: false })}
            disabled={!dirty}
            className={cn("rounded-full px-2 py-0.5 text-[11px] outline-none focus-visible:ring-2 focus-visible:ring-ring", dirty ? "bg-warn/15 text-warn hover:bg-warn/25" : "text-faint")}
            aria-label={dirty ? "Unsaved changes. Save (⌘S)" : "Saved"}
          >
            {dirty ? "Unsaved · ⌘S" : "Saved"}
          </button>
        )}
        <Button size="sm" variant="ghost" className="ml-auto shrink-0 text-faint" onClick={() => void openExternal()} disabled={!name} aria-label="Open in VS Code">
          <IconBrandVscode aria-hidden /> VS Code
        </Button>
      </header>
      <div className="min-h-0 flex-1">
        {name ? (
          <Editor name={name} code={code} onChange={setCode} errorLine={errorLine} jump={jump} extra={lspExtension} />
        ) : (
          <WidgetEmpty message={listError ? `Strategies unavailable: ${listError}` : "No strategies yet. Make one from the menu above."} />
        )}
      </div>
      <RunBar />
    </section>
  );
}

/** Reload the editor when the file is saved elsewhere (VS Code). */
function useExternalWatch(name: string | null) {
  useEffect(() => {
    if (!name) return;
    let stop: (() => void) | undefined;
    let alive = true;
    source.strategyWatch(name, (ms) => void onExternalChange(ms)).then(
      (s) => (alive ? (stop = s) : s()),
      (e) => console.warn("strategy watch failed", e),
    );
    return () => {
      alive = false;
      stop?.();
    };
  }, [name]);
}
