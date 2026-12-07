import { useEffect, useState } from "react";
import { cn } from "@/lib/utils";

// ponytail: local state until the boards/ui store (todo step 3)
const MODES = ["Trade", "Edit"] as const;
const SECTIONS = ["Boards", "Globe", "News"] as const;

export function TopNav() {
  const [mode, setMode] = useState<(typeof MODES)[number]>("Trade");
  const [section, setSection] = useState<(typeof SECTIONS)[number]>("Boards");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey && e.key === "e") {
        e.preventDefault();
        setMode((m) => (m === "Trade" ? "Edit" : "Trade"));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div data-tauri-drag-region className="flex h-14 shrink-0 items-center gap-6">
      <div role="tablist" aria-label="Board mode (⌘E)" className="flex rounded-[18px] bg-background/60 p-1">
        {MODES.map((m) => (
          <button
            key={m}
            type="button"
            role="tab"
            aria-selected={mode === m}
            onClick={() => setMode(m)}
            className={cn(
              "h-10 rounded-chip px-5 text-[15px] transition-colors duration-150",
              mode === m ? "bg-panel text-foreground" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {m}
          </button>
        ))}
      </div>

      <div className="h-7 w-px bg-line" />

      <nav className="flex items-center gap-7">
        {SECTIONS.map((s) => (
          <button
            key={s}
            type="button"
            aria-current={section === s ? "page" : undefined}
            onClick={() => setSection(s)}
            className={cn(
              "text-[15px] transition-colors duration-150",
              section === s ? "text-foreground" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {s}
          </button>
        ))}
      </nav>
    </div>
  );
}
