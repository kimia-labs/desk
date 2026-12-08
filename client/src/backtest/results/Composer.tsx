import { useState } from "react";
import { IconArrowUp, IconPaperclip, IconPlus } from "@tabler/icons-react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { Pills } from "../Pills";
import { setDraft, useBacktest } from "../useBacktest";

export const COMPOSER_ID = "bt-composer";

const MODES = [
  { value: "ask", label: "Ask" },
  { value: "plan", label: "Plan" },
] as const;
type Mode = (typeof MODES)[number]["value"];

/**
 * Reference composer: text, + (attach the shown run), Ask (answers only) / Plan (edits shown as a
 * diff), send. The agent itself lands in phase 3; until then send stays off.
 */
export function Composer() {
  const draft = useBacktest((s) => s.draft);
  const hasRun = useBacktest((s) => s.shown !== null);
  const [mode, setMode] = useState<Mode>("ask");
  const [attach, setAttach] = useState(true);
  const agentReady = false;

  return (
    <div className="shrink-0 px-3 pb-2">
      <div className="flex flex-col gap-2 rounded-panel bg-panel p-3 ring-1 ring-line focus-within:ring-white/20">
        <label htmlFor={COMPOSER_ID} className="sr-only">
          Ask about this strategy
        </label>
        <textarea
          id={COMPOSER_ID}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          rows={2}
          placeholder={mode === "ask" ? "Ask about this run…" : "Describe a change to the strategy…"}
          className="field-sizing-content max-h-40 min-h-11 resize-none bg-transparent px-1 text-[14px] text-foreground outline-none placeholder:text-faint select-text"
        />
        <div className="flex items-center gap-2">
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                aria-pressed={attach}
                disabled={!hasRun}
                onClick={() => setAttach((a) => !a)}
                aria-label="Attach the shown run"
                className={cn(
                  "grid size-9 place-items-center rounded-full ring-1 outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40",
                  attach && hasRun ? "bg-panel-2 text-foreground ring-white/15" : "text-muted-foreground ring-line hover:text-foreground",
                )}
              >
                {attach && hasRun ? <IconPaperclip className="size-4" aria-hidden /> : <IconPlus className="size-4" aria-hidden />}
              </button>
            </TooltipTrigger>
            <TooltipContent>{attach && hasRun ? "Run attached: stats, trades and log go with the question" : "Attach the shown run"}</TooltipContent>
          </Tooltip>
          <Pills label="Agent mode" value={mode} options={MODES} onChange={setMode} className="ml-auto" />
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                aria-label="Send"
                aria-disabled={!agentReady || !draft.trim()}
                onClick={(e) => e.preventDefault()}
                className="grid size-9 place-items-center rounded-full bg-primary text-primary-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring aria-disabled:opacity-40"
              >
                <IconArrowUp className="size-5" aria-hidden />
              </button>
            </TooltipTrigger>
            <TooltipContent>{agentReady ? "Send (↵)" : "The strategy agent isn't connected yet"}</TooltipContent>
          </Tooltip>
        </div>
      </div>
    </div>
  );
}
