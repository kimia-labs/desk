import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";
import { VenueLogo } from "@/components/market";
import { HOTKEY_ACTIONS, HOTKEY_LABEL, formatCombo } from "@/lib/hotkeys";
import { VENUE_LABEL, type Venue } from "@/model";
import { useBoards } from "@/store/boards";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { openSettings, useUi } from "@/store/ui";
import { CATALOG, REGISTRY } from "@/widgets/registry";
import { addWidgetToBoard } from "@/overlays/WidgetPalette";
import { runTradingHotkey } from "@/shell/tradingHotkeys";
import { openBacktestWindow } from "@/backtest/openWindow";

/** ⌘K: jump to market (focused widget's link group, else red), add widget, switch board, trading hotkeys, settings. */
export function CommandPalette() {
  const open = useUi((s) => s.commandOpen);
  const boards = useBoards((s) => s.boards);
  const markets = useMarket((s) => s.markets);
  const hotkeys = useSettings((s) => s.hotkeys);
  const close = () => useUi.getState().set({ commandOpen: false });
  const run = (fn: () => void) => () => {
    fn();
    close();
  };

  const jumpTo = (symbol: string, venue: Venue) => {
    const { boards, activeBoardId, focusedWidgetId, setLinkMarket } = useBoards.getState();
    const focused = boards.find((b) => b.id === activeBoardId)?.widgets.find((w) => w.id === focusedWidgetId);
    setLinkMarket(focused && focused.link !== "none" ? focused.link : "red", { symbol, venue });
  };

  return (
    <CommandDialog open={open} onOpenChange={(o) => useUi.getState().set({ commandOpen: o })}>
      <Command>
      <CommandInput placeholder="Jump to market, add widget, switch board…" />
      <CommandList>
        <CommandEmpty>Nothing matches.</CommandEmpty>
        <CommandGroup heading="Markets">
          {markets.map((m) => (
            <CommandItem key={m.id} value={`market ${m.name} ${m.symbol} ${VENUE_LABEL[m.venue]}`} onSelect={run(() => jumpTo(m.symbol, m.venue))}>
              <VenueLogo venue={m.venue} />
              <span className="truncate">{m.name}</span>
              <span className="ml-auto text-[11px] text-muted-foreground">{VENUE_LABEL[m.venue]}</span>
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup heading="Add widget">
          {CATALOG.filter((w) => REGISTRY[w.type]).map((w) => (
            <CommandItem key={w.type} value={`add widget ${w.title}`} onSelect={run(() => addWidgetToBoard(w.type))}>
              Add {w.title}
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup heading="Boards">
          {boards.map((b, i) => (
            <CommandItem key={b.id} value={`board ${b.name} ${i}`} onSelect={run(() => useBoards.getState().setActiveBoard(b.id))}>
              Switch to {b.name}
              {i < 9 && <span className="ml-auto font-mono text-[11px] text-muted-foreground">⌘{i + 1}</span>}
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup heading="Trading">
          {HOTKEY_ACTIONS.map((action) => (
            <CommandItem key={action} value={`trade ${HOTKEY_LABEL[action]}`} onSelect={run(() => runTradingHotkey(action))}>
              {HOTKEY_LABEL[action]}
              <kbd className="ml-auto font-mono text-[11px] text-muted-foreground">{formatCombo(hotkeys[action])}</kbd>
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup heading="App">
          <CommandItem value="open settings" onSelect={run(() => openSettings())}>
            Open settings
            <span className="ml-auto font-mono text-[11px] text-muted-foreground">⌘,</span>
          </CommandItem>
          <CommandItem value="open portfolio" onSelect={run(() => useUi.getState().set({ view: "portfolio" }))}>
            Open portfolio
          </CommandItem>
          <CommandItem value="open backtest strategy" onSelect={run(openBacktestWindow)}>
            Open backtest
          </CommandItem>
        </CommandGroup>
      </CommandList>
      </Command>
    </CommandDialog>
  );
}
