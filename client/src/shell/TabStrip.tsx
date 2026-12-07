import { useState } from "react";
import { IconLayoutDashboard, IconX } from "@tabler/icons-react";
import { cn } from "@/lib/utils";

type Tab =
  | { id: string; kind: "coin"; symbol: string; price: string }
  | { id: string; kind: "board"; name: string; widgets: number };

// ponytail: static tabs until the boards/market stores (todo steps 3–4)
const INITIAL_TABS: Tab[] = [
  { id: "board-default", kind: "board", name: "Default", widgets: 9 },
  { id: "sol", kind: "coin", symbol: "SOL-PERP", price: "$196.61" },
  { id: "btc", kind: "coin", symbol: "BTC-PERP", price: "$97,120.50" },
  { id: "hype", kind: "coin", symbol: "HYPE-PERP", price: "$24.70" },
];

export function TabStrip() {
  const [tabs, setTabs] = useState(INITIAL_TABS);
  const [activeId, setActiveId] = useState(INITIAL_TABS[0].id);

  const closeTab = (id: string) => setTabs((all) => all.filter((t) => t.id !== id));

  return (
    <div role="tablist" aria-label="Open tabs" className="flex h-14 shrink-0 gap-2 overflow-x-auto">
      {tabs.map((tab) => {
        const isActive = tab.id === activeId;
        const title = tab.kind === "coin" ? tab.symbol : tab.name;
        const subtitle = tab.kind === "coin" ? tab.price : `${tab.widgets} widgets`;
        return (
          <div
            key={tab.id}
            className={cn(
              "group flex max-w-[300px] min-w-[180px] flex-1 basis-0 items-center rounded-[18px] pr-3 transition-colors duration-150",
              isActive ? "bg-panel" : "bg-panel/50 hover:bg-panel/80",
            )}
          >
            <button
              type="button"
              role="tab"
              aria-selected={isActive}
              onClick={() => setActiveId(tab.id)}
              className="flex h-full min-w-0 flex-1 items-center gap-3 pl-2 text-left"
            >
              <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-background/60 text-[13px] font-semibold">
                {tab.kind === "coin" ? tab.symbol[0] : <IconLayoutDashboard className="h-5 w-5" aria-hidden />}
              </span>
              <span className="flex min-w-0 flex-col">
                <span className="truncate text-[15px] font-medium">{title}</span>
                <span className={cn("truncate text-[12px] text-muted-foreground", tab.kind === "coin" && "font-mono")}>
                  {subtitle}
                </span>
              </span>
            </button>
            <button
              type="button"
              onClick={() => closeTab(tab.id)}
              aria-label={`Close ${title}`}
              className="flex h-7 w-7 shrink-0 items-center justify-center rounded-control text-muted-foreground hover:bg-panel-2 hover:text-foreground"
            >
              <IconX className="h-4 w-4" aria-hidden />
            </button>
          </div>
        );
      })}
    </div>
  );
}
