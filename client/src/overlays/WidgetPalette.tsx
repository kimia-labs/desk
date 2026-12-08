import { useEffect, useState, type KeyboardEvent } from "react";
import { AnimatePresence, motion } from "motion/react";
import { IconPlus, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { createWidget } from "@/board/defaultBoard";
import { cn } from "cn";
import { isModalOpen } from "@/lib/hotkeys";
import { useBoards, type WidgetType } from "@/store/boards";
import { useUi } from "@/store/ui";
import { CATALOG, REGISTRY } from "@/widgets/registry";
import type { WidgetGroup } from "@/widgets/types";
import { WIDGET_ICON } from "./widgetIcons";

type CatalogEntry = (typeof CATALOG)[number];
type Flash = { type: WidgetType; at: number };

const GROUPS: WidgetGroup[] = ["Place trades", "Market data", "Your activity", "Tools"];
const FLASH_MS = 600;
const ADD_BUTTON = "button[data-add]:not(:disabled)";

export function addWidgetToBoard(type: WidgetType) {
  const module = REGISTRY[type];
  if (!module) return;
  useBoards.getState().addWidget(createWidget(type), module.defaultSize);
  useUi.getState().set({ view: "board" });
}

const closePalette = () => useUi.getState().set({ widgetPaletteOpen: false });
const isBuilt = (type: WidgetType) => !!REGISTRY[type];

function matchesQuery(entry: CatalogEntry, query: string) {
  const q = query.trim().toLowerCase();
  return !q || entry.title.toLowerCase().includes(q) || entry.blurb.toLowerCase().includes(q);
}

/** Right-side, non-modal drawer: the board stays usable while adding several widgets. */
export function WidgetPalette() {
  const open = useUi((s) => s.widgetPaletteOpen);
  return <AnimatePresence>{open && <WidgetDrawer key="widget-drawer" />}</AnimatePresence>;
}

function WidgetDrawer() {
  const [query, setQuery] = useState("");
  const [flash, setFlash] = useState<Flash | null>(null);
  useEscapeToClose();
  useRestoreFocusOnClose();
  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => setFlash(null), FLASH_MS);
    return () => clearTimeout(timer);
  }, [flash]);

  const matches = CATALOG.filter((w) => matchesQuery(w, query));
  const add = (type: WidgetType) => {
    if (!isBuilt(type)) return;
    addWidgetToBoard(type);
    setFlash({ type, at: Date.now() });
  };
  const addFirstMatch = () => {
    const first = matches.find((w) => isBuilt(w.type));
    if (first) add(first.type);
  };

  return (
    <motion.aside
      role="dialog"
      aria-label="Add Widget"
      data-widget-drawer
      onKeyDown={moveFocusWithArrows}
      initial={{ x: "100%" }}
      animate={{ x: 0 }}
      exit={{ x: "100%" }}
      transition={{ duration: 0.18, ease: "easeOut" }}
      className="fixed top-14 right-0 bottom-0 z-40 flex w-[360px] flex-col border-l border-line bg-popover text-popover-foreground shadow-2xl"
    >
      <header className="flex items-center justify-between px-4 pt-4 pb-3">
        <h2 className="text-[15px] font-medium">Add Widget</h2>
        <Button variant="ghost" size="icon" aria-label="Close" onClick={closePalette}>
          <IconX aria-hidden />
        </Button>
      </header>
      <div className="px-4 pb-3">
        <Input
          autoFocus
          type="search"
          placeholder="Search widgets"
          aria-label="Search widgets"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && addFirstMatch()}
        />
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-4">
        {GROUPS.map((group) => (
          <WidgetGroupSection
            key={group}
            group={group}
            entries={matches.filter((w) => w.group === group)}
            flashed={flash?.type}
            onAdd={add}
          />
        ))}
        {matches.length === 0 && <p className="px-2 py-6 text-center text-[13px] text-muted-foreground">No widgets match</p>}
      </div>
      <p className="sr-only" aria-live="polite">
        {flash ? `Added ${CATALOG.find((w) => w.type === flash.type)?.title}` : ""}
      </p>
    </motion.aside>
  );
}

function WidgetGroupSection({
  group,
  entries,
  flashed,
  onAdd,
}: {
  group: WidgetGroup;
  entries: CatalogEntry[];
  flashed?: WidgetType;
  onAdd: (type: WidgetType) => void;
}) {
  if (entries.length === 0) return null;
  return (
    <section className="flex flex-col pt-2">
      <h3 className="px-2 pb-1 text-[11px] font-medium tracking-wide text-muted-foreground uppercase">{group}</h3>
      {entries.map((w) => (
        <WidgetRow key={w.type} entry={w} isFlashing={flashed === w.type} onAdd={onAdd} />
      ))}
    </section>
  );
}

function WidgetRow({ entry, isFlashing, onAdd }: { entry: CatalogEntry; isFlashing: boolean; onAdd: (type: WidgetType) => void }) {
  const built = isBuilt(entry.type);
  const Icon = WIDGET_ICON[entry.type];
  return (
    <div
      onClick={() => onAdd(entry.type)}
      className={cn(
        "group flex items-center gap-3 rounded-chip px-2 py-2 transition-colors duration-300",
        built ? "cursor-pointer hover:bg-white/[0.06] focus-within:bg-white/[0.06]" : "cursor-not-allowed opacity-50",
        isFlashing && "bg-primary/20 hover:bg-primary/20 focus-within:bg-primary/20",
      )}
    >
      <span className="flex size-9 shrink-0 items-center justify-center rounded-chip bg-white/[0.06] ring-1 ring-white/[0.06]">
        <Icon aria-hidden className="size-[18px]" />
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-[13px] font-medium">{entry.title}</span>
        <span className="truncate text-[11px] text-muted-foreground">{built ? entry.blurb : "Coming soon"}</span>
      </span>
      <Button
        data-add
        variant="ghost"
        size="icon"
        disabled={!built}
        aria-label={`Add ${entry.title}`}
        onClick={(e) => {
          e.stopPropagation();
          onAdd(entry.type);
        }}
        className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 disabled:hidden"
      >
        <IconPlus aria-hidden />
      </Button>
    </div>
  );
}

function moveFocusWithArrows(e: KeyboardEvent<HTMLElement>) {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  const stops = [...e.currentTarget.querySelectorAll<HTMLElement>(`input[type=search], ${ADD_BUTTON}`)];
  const current = stops.indexOf(document.activeElement as HTMLElement);
  const step = e.key === "ArrowDown" ? 1 : -1;
  const next = stops[Math.min(Math.max(current + step, 0), stops.length - 1)];
  e.preventDefault();
  next?.focus();
}

/** Esc closes from anywhere, unless a modal dialog opened on top is handling it. */
function useEscapeToClose() {
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || isModalOpen()) return;
      closePalette();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** Captured during render: autoFocus moves focus into the drawer before effects run. */
function useRestoreFocusOnClose() {
  const [opener] = useState(() => document.activeElement as HTMLElement | null);
  useEffect(() => () => void (document.activeElement === document.body && opener?.focus()), [opener]);
}
