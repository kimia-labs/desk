import { createContext, useContext, useEffect, useRef, type ReactNode } from "react";
import { motion, useReducedMotion } from "motion/react";
import { toast } from "sonner";
import { IconChevronDown, IconCopy, IconSettings, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { VenueLogo } from "@/components/market";
import type { MouseEvent } from "react";
import { cn } from "@/lib/utils";
import { FOCUS_RING } from "@/shell/navClasses";
import { formatTimeAgo } from "@/lib/format";
import { openExternal } from "@/lib/persist";
import { useNow } from "@/lib/useNow";
import type { MarketRef, Venue } from "@/model";
import { MarketPicker } from "@/board/marketPicker/MarketPicker";
import { WidgetEmpty, WidgetLoading, useStaleSince } from "@/board/WidgetStates";
import { LINK_COLORS, useBoards, useWidgetMarket, type LinkColor, type WidgetInstance } from "@/store/boards";
import { VENUES as ALL_VENUES, marketLabel, resolveMarkets, useMarket } from "@/store/market";
import type { AnyWidgetModule } from "@/widgets/types";

const UNDO_TOAST_MS = 5000;
const stopDragStart = (e: MouseEvent) => e.stopPropagation();

export const LINK_DOT: Record<LinkColor, string> = {
  none: "border border-neutral-500 bg-transparent",
  red: "bg-link-red",
  blue: "bg-link-blue",
  green: "bg-link-green",
  yellow: "bg-link-yellow",
};

const LINK_NAME: Record<LinkColor, string> = { none: "No link", red: "Red", blue: "Blue", green: "Green", yellow: "Yellow" };

export function LinkDot({ link, className }: { link: LinkColor; className?: string }) {
  return <span aria-hidden className={cn("inline-block h-2.5 w-2.5 shrink-0 rounded-full", LINK_DOT[link], className)} />;
}

/** Own component so only the dot ticks each second, not the whole widget. */
function StaleDot({ venues }: { venues: Venue[] }) {
  const now = useNow();
  const staleSince = useStaleSince(venues, now);
  if (staleSince === null) return null;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span role="status" aria-label="Stale data" className="h-2 w-2 shrink-0 rounded-full bg-warn" />
      </TooltipTrigger>
      <TooltipContent>Last update {formatTimeAgo(staleSince, now)} ago</TooltipContent>
    </Tooltip>
  );
}

const PLACED_HIGHLIGHT_MS = 1600;

/** Just-placed widget: scroll it into view and highlight it once, so the user sees where it went. */
function usePlacedHighlight(widgetId: string) {
  const ref = useRef<HTMLDivElement>(null);
  const isPlaced = useBoards((s) => s.placedWidgetId === widgetId);
  const prefersReducedMotion = useReducedMotion();
  useEffect(() => {
    if (!isPlaced) return;
    // next frame: RGL has positioned the new item by then
    const frame = requestAnimationFrame(() =>
      ref.current?.scrollIntoView({ block: "nearest", behavior: prefersReducedMotion ? "auto" : "smooth" }),
    );
    const timer = setTimeout(() => useBoards.getState().clearPlaced(), PLACED_HIGHLIGHT_MS);
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(timer);
    };
  }, [isPlaced, prefersReducedMotion]);
  return { ref, isPlaced };
}

/** Frame controls handed to the header bar, wherever it renders (frame or an `ownsHeader` View). */
type FrameChrome = {
  module: AnyWidgetModule;
  market?: MarketRef;
  selectMarket: (ref: MarketRef) => void;
  leading: ReactNode;
  trailing: ReactNode;
};

const FrameChromeContext = createContext<FrameChrome | null>(null);

function useFrameChrome(): FrameChrome {
  const chrome = useContext(FrameChromeContext);
  if (!chrome) throw new Error("Widget header rendered outside WidgetFrame");
  return chrome;
}

/** Drag-handle bar: link dot, the caller's title content, stale dot, settings, remove. */
export function WidgetHeader({ className, children }: { className?: string; children: ReactNode }) {
  const { leading, trailing } = useFrameChrome();
  return (
    <header
      className={cn(
        "widget-drag-handle flex h-[var(--widget-header-h)] shrink-0 cursor-grab items-center gap-2 border-b border-line px-3 active:cursor-grabbing",
        className,
      )}
    >
      {leading}
      {children}
      {trailing}
    </header>
  );
}

/** The frame's market picker (link-group aware), opened by `children`. */
export function WidgetMarketPicker({ children }: { children: ReactNode }) {
  const { module, market, selectMarket } = useFrameChrome();
  return (
    <MarketPicker value={market} onSelect={selectMarket} supports={module.supports} allowsMerged={module.allowsMerged} onlyKind={module.marketKind}>
      {children}
    </MarketPicker>
  );
}

function FrameTitle({ module, market }: { module: AnyWidgetModule; market?: MarketRef }) {
  return (
    <>
      {module.usesMarket && (
        <WidgetMarketPicker>
          <button
            type="button"
            className={cn("flex min-w-0 items-center gap-1.5 rounded-md px-1 py-0.5 text-[12px] font-medium hover:bg-panel-2", FOCUS_RING)}
          >
            {market && market.venue !== "merged" && <VenueLogo venue={market.venue} size={13} />}
            <span className="truncate">{market ? marketLabel(market) : "Pick market"}</span>
            <IconChevronDown className="h-3 w-3 shrink-0 text-muted-foreground" aria-hidden />
          </button>
        </WidgetMarketPicker>
      )}
      <span className="truncate text-[12px] text-muted-foreground">{module.title}</span>
    </>
  );
}

type Props = { widget: WidgetInstance; module: AnyWidgetModule };

export function WidgetFrame({ widget, module }: Props) {
  const placed = usePlacedHighlight(widget.id);
  const { updateWidget, removeWidget, setLinkMarket, focusWidget } = useBoards.getState();

  const remove = () => {
    const { activeBoardId, boards } = useBoards.getState();
    const item = boards.find((b) => b.id === activeBoardId)?.layout.find((l) => l.i === widget.id);
    removeWidget(widget.id);
    if (!item || !activeBoardId) return;
    toast(`Removed ${module.title}`, {
      duration: UNDO_TOAST_MS,
      action: { label: "Undo", onClick: () => useBoards.getState().restoreWidget(widget, item, activeBoardId) },
    });
  };
  const market = useWidgetMarket(widget);
  // re-renders every widget once markets arrive (findMarket reads the store non-reactively)
  const ready = useMarket((s) => s.ready);

  const venues = module.usesMarket && market ? resolveMarkets(market).map((m) => m.venue) : ALL_VENUES;

  const selectMarket = (ref: MarketRef) => {
    if (widget.link === "none") updateWidget(widget.id, { config: { ...widget.config, market: ref } });
    else setLinkMarket(widget.link, ref);
  };

  const showsView = ready && (!module.usesMarket || market !== undefined);
  const leading = <LinkMenu link={widget.link} onChange={(link) => updateWidget(widget.id, { link })} />;
  const trailing = (
    <>
      <StaleDot venues={venues} />
      <FrameControls widget={widget} module={module} onRemove={remove} />
    </>
  );

  return (
    <motion.div
      ref={placed.ref}
      initial={{ opacity: 0, scale: 0.98 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={{ duration: 0.2, ease: "easeOut" }}
      onMouseDownCapture={() => focusWidget(widget.id)}
      className={cn(
        // border, not outline: the board's scroll container clips outlines at its edges
        "flex h-full flex-col overflow-hidden rounded-panel border border-transparent bg-panel transition-[border-color,box-shadow] duration-200",
        placed.isPlaced && "border-solid border-primary shadow-[0_0_0_3px_color-mix(in_oklch,var(--primary)_35%,transparent)]",
      )}
    >
      <FrameChromeContext.Provider value={{ module, market, selectMarket, leading, trailing }}>
        {!(module.ownsHeader && showsView) && (
          <WidgetHeader>
            <FrameTitle module={module} market={market} />
          </WidgetHeader>
        )}

        <div className="min-h-0 flex-1">
          {!ready ? (
            <WidgetLoading />
          ) : module.usesMarket && !market ? (
            <WidgetEmpty message="No market selected." />
          ) : (
            <module.View id={widget.id} config={widget.config} market={market as MarketRef} />
          )}
        </div>
        {module.dataBy === "coingecko" && <CoinGeckoAttribution />}
      </FrameChromeContext.Provider>
    </motion.div>
  );
}

function CoinGeckoAttribution() {
  return (
    <footer className="flex h-5 shrink-0 items-center justify-end border-t border-line px-3 text-[10px] text-faint">
      <button type="button" onClick={() => void openExternal("https://www.coingecko.com/en/api")} className="hover:text-foreground">
        Data by CoinGecko
      </button>
    </footer>
  );
}

function FrameControls({ widget, module, onRemove }: { widget: WidgetInstance; module: AnyWidgetModule; onRemove: () => void }) {
  const { updateWidget } = useBoards.getState();
  return (
    <div className="ml-auto flex shrink-0 items-center gap-0.5">
      <Popover>
        <PopoverTrigger asChild>
          <Button variant="ghost" size="icon-xs" aria-label={`${module.title} settings`}>
            <IconSettings aria-hidden />
          </Button>
        </PopoverTrigger>
        <PopoverContent align="end" className="flex w-64 flex-col gap-3">
          <module.Settings config={widget.config} onChange={(config) => updateWidget(widget.id, { config })} />
          <Separator />
          <div className="flex items-center justify-between text-[12px]">
            <span className="text-muted-foreground">Link group</span>
            <LinkMenu link={widget.link} onChange={(link) => updateWidget(widget.id, { link })} withLabel />
          </div>
          <Button variant="secondary" size="sm" onClick={() => useBoards.getState().duplicateWidget(widget.id)}>
            <IconCopy aria-hidden /> Duplicate
          </Button>
        </PopoverContent>
      </Popover>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={`Remove ${module.title}`}
        className="hover:text-neg"
        onMouseDown={stopDragStart}
        onClick={onRemove}
      >
        <IconX aria-hidden />
      </Button>
    </div>
  );
}

function LinkMenu({ link, onChange, withLabel }: { link: LinkColor; onChange: (l: LinkColor) => void; withLabel?: boolean }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={`Link group: ${LINK_NAME[link]}`}
          className={cn("flex h-6 shrink-0 items-center gap-1.5 rounded-md px-1 text-[12px] hover:bg-panel-2", FOCUS_RING)}
        >
          <LinkDot link={link} />
          {withLabel && LINK_NAME[link]}
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        <DropdownMenuLabel>Link group</DropdownMenuLabel>
        {LINK_COLORS.map((color) => (
          <DropdownMenuItem key={color} onSelect={() => onChange(color)}>
            <LinkDot link={color} /> {LINK_NAME[color]}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
