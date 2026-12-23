import { useState } from "react";
import { toast } from "sonner";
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
import { useSpotHits } from "@/board/marketPicker/useSpotHits";
import { CoinIcon } from "@/components/market";
import { TokenIcon } from "@/components/TokenIcon";
import { MarketName } from "@/components/MarketName";
import { loadSpot } from "@/data/connect";
import { toErrorDto } from "@/data/source";
import { HOTKEY_ACTIONS, HOTKEY_LABEL, formatCombo } from "@/lib/hotkeys";
import { formatUsd } from "@/lib/format";
import { VENUE_LABEL, type Venue } from "@/model";
import { useBoards } from "@/store/boards";
import { canTrade, useAccount } from "@/store/account";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { openPortfolioAt, openSend, openSettings, useUi } from "@/store/ui";
import { CATALOG, REGISTRY } from "@/widgets/registry";
import { addWidgetToBoard } from "@/overlays/WidgetPalette";
import { openGuide } from "@/shell/GuideStrip";
import { runTradingHotkey } from "@/shell/tradingHotkeys";
import { openBacktestWindow } from "@/backtest/openWindow";

/** ⌘K: jump to market (focused widget's link group, else red), add widget, switch board, trading hotkeys, settings. */
export function CommandPalette() {
  const open = useUi((s) => s.commandOpen);
  const canSend = useAccount((s) => canTrade(s.wallet));
  const boards = useBoards((s) => s.boards);
  const markets = useMarket((s) => s.markets);
  const hotkeys = useSettings((s) => s.hotkeys);
  const [query, setQuery] = useState("");
  const tokens = useSpotHits(open ? query : "").filter((h) => !markets.some((m) => m.venue === "solana" && m.symbol === h.mint));
  const setOpen = (commandOpen: boolean) => {
    if (!commandOpen) setQuery("");
    useUi.getState().set({ commandOpen });
  };
  const close = () => setOpen(false);
  const run = (fn: () => void) => () => {
    fn();
    close();
  };

  const jumpTo = (symbol: string, venue: Venue) => {
    const { boards, activeBoardId, focusedWidgetId, setLinkMarket } = useBoards.getState();
    const focused = boards.find((b) => b.id === activeBoardId)?.widgets.find((w) => w.id === focusedWidgetId);
    setLinkMarket(focused && focused.link !== "none" ? focused.link : "red", { symbol, venue });
  };
  const openToken = (mint: string) =>
    loadSpot(mint).then(
      () => jumpTo(mint, "solana"),
      (e: unknown) => toast.error(`Could not load token: ${toErrorDto(e).message}`),
    );

  return (
    <CommandDialog open={open} onOpenChange={setOpen}>
      <Command>
      <CommandInput value={query} onValueChange={setQuery} placeholder="Jump to market, add widget, switch board…" />
      <CommandList>
        <CommandEmpty>Nothing matches.</CommandEmpty>
        <CommandGroup heading="Markets">
          {markets.map((m) => (
            <CommandItem key={m.id} value={`market ${m.name} ${m.symbol} ${VENUE_LABEL[m.venue]}`} onSelect={run(() => jumpTo(m.symbol, m.venue))}>
              <MarketName venue={m.venue} symbol={m.symbol} />
              <span className="ml-auto text-[11px] text-muted-foreground">{VENUE_LABEL[m.venue]}</span>
            </CommandItem>
          ))}
        </CommandGroup>
        {tokens.length > 0 && (
          <CommandGroup heading="Solana tokens">
            {tokens.map((t) => (
              <CommandItem key={t.mint} value={`token ${t.symbol} ${t.name} ${t.mint}`} onSelect={run(() => openToken(t.mint))}>
                {t.image ? <CoinIcon symbol={t.symbol} src={t.image} size={16} /> : <TokenIcon mint={t.mint} symbol={t.symbol} className="" />}
                {t.symbol}
                <span className="truncate text-muted-foreground">{t.name}</span>
                <span className="ml-auto text-[11px] text-muted-foreground">{t.liquidityUsd === undefined ? "" : `${formatUsd(t.liquidityUsd, 0)} liquidity`}</span>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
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
              {i < 9 && <span className="ml-auto tabular-nums text-[11px] text-muted-foreground">⌘{i + 1}</span>}
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup heading="Trading">
          {HOTKEY_ACTIONS.map((action) => (
            <CommandItem key={action} value={`trade ${HOTKEY_LABEL[action]}`} onSelect={run(() => runTradingHotkey(action))}>
              {HOTKEY_LABEL[action]}
              <kbd className="ml-auto tabular-nums text-[11px] text-muted-foreground">{formatCombo(hotkeys[action])}</kbd>
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup heading="App">
          <CommandItem value="open settings" onSelect={run(() => openSettings())}>
            Open settings
            <span className="ml-auto tabular-nums text-[11px] text-muted-foreground">⌘,</span>
          </CommandItem>
          <CommandItem value="open portfolio" onSelect={run(() => useUi.getState().set({ view: "portfolio" }))}>
            Open portfolio
          </CommandItem>
          <CommandItem value="open trade history tax pnl by month" onSelect={run(() => openPortfolioAt("history"))}>
            Open trade history
          </CommandItem>
          <CommandItem value="open transfers deposits withdrawals sends" onSelect={run(() => openPortfolioAt("transfers"))}>
            Open transfers
          </CommandItem>
          {canSend && (
            <CommandItem value="send sol usdc token withdraw from wallet" onSelect={run(openSend)}>
              Send from wallet
            </CommandItem>
          )}
          <CommandItem value="open order log" onSelect={run(() => openPortfolioAt("order-log"))}>
            Open order log
          </CommandItem>
          <CommandItem value="open first trade guide getting started help" onSelect={run(openGuide)}>
            Open first trade guide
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
