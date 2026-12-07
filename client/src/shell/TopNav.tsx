import { useState } from "react";
import { motion } from "motion/react";
import { IconCheck, IconPencil, IconSearch } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { useBoards } from "@/store/boards";
import { useUi } from "@/store/ui";

// ponytail: Globe/News are placeholders until defined; Boards is the only live section
const SECTIONS = ["Boards", "Globe", "News"] as const;

export function TopNav() {
  const [section, setSection] = useState<(typeof SECTIONS)[number]>("Boards");
  const editMode = useBoards((s) => s.editMode);

  return (
    <div data-tauri-drag-region className="flex h-14 shrink-0 items-center gap-6">
      <button
        type="button"
        onClick={() => useUi.getState().set({ commandOpen: true })}
        aria-label="Search markets, widgets and boards (⌘K)"
        className="flex h-12 w-[300px] shrink-0 items-center gap-3 rounded-[18px] bg-background/60 px-4 text-[14px] text-muted-foreground transition-colors duration-150 hover:text-foreground"
      >
        <IconSearch className="h-[18px] w-[18px]" aria-hidden />
        <span className="flex-1 text-left">Search markets, widgets…</span>
        <kbd className="rounded-md bg-panel px-1.5 py-0.5 font-mono text-[11px] text-faint">⌘K</kbd>
      </button>

      <div className="h-7 w-px bg-line" />

      <nav className="flex items-center gap-7">
        {SECTIONS.map((s) => (
          <button
            key={s}
            type="button"
            aria-current={section === s ? "page" : undefined}
            onClick={() => setSection(s)}
            className={cn(
              "relative py-1 text-[15px] transition-colors duration-150",
              section === s ? "text-foreground" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {s}
            {section === s && (
              <motion.span
                layoutId="nav-underline"
                className="absolute inset-x-0 -bottom-1 h-0.5 rounded-full bg-foreground"
                transition={{ type: "spring", stiffness: 500, damping: 40 }}
              />
            )}
          </button>
        ))}
      </nav>

      <div className="ml-auto flex items-center gap-2">
        <Button
          variant={editMode ? "default" : "secondary"}
          className={cn("h-10 rounded-chip px-4", !editMode && "bg-panel hover:bg-panel-2")}
          aria-pressed={editMode}
          onClick={() => useBoards.getState().setEditMode(!editMode)}
        >
          {editMode ? <IconCheck aria-hidden /> : <IconPencil aria-hidden />}
          {editMode ? "Done" : "Edit"}
        </Button>
      </div>
    </div>
  );
}
