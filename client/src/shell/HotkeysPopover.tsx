import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { toast } from "sonner";
import { IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { bindProblem, commandForCombo } from "@/lib/cli/binds";
import { parse } from "@/lib/cli/parser";
import { expand } from "@/lib/cli/resolve";
import { runCli } from "@/lib/cli/run";
import { shortKey } from "@/lib/format";
import { actionForCombo, formatCombo, isModalOpen, keyCombo } from "@/lib/hotkeys";
import { cn } from "@/lib/utils";
import type { MarketRef } from "@/model";
import { blockedByTyping } from "@/shell/tradingHotkeys";
import { switchWallet } from "@/overlays/settings/walletActions";
import { useAccount } from "@/store/account";
import { useBoards } from "@/store/boards";
import { useCli, type BindScope, type CliBind } from "@/store/cli";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";

// Top-nav hotkeys popover (ui-brief-3 §7): key binds that run CLI commands, plus the CLI's
// variables and aliases. The bind listener lives here so it's active whenever the nav renders.

const FALLBACK_SYMBOL = "SOL";
const NO_WALLET = "none";
const LIST = "flex max-h-56 flex-col gap-1 overflow-auto";
const ROW = "flex h-8 items-center gap-2 rounded-md bg-panel-2/50 px-2 text-[12px]";
const EMPTY = "py-6 text-center text-[12px] text-muted-foreground";

type BoardsState = ReturnType<typeof useBoards.getState>;

/** Same rule as useWidgetMarket for the focused widget: link group's market, else its own config. */
function focusedMarket(s: BoardsState): MarketRef | undefined {
  const widget = s.boards.find((b) => b.id === s.activeBoardId)?.widgets.find((w) => w.id === s.focusedWidgetId);
  if (!widget) return undefined;
  const group = widget.link === "none" ? undefined : s.linkGroups[widget.link];
  return group ?? (widget.config.market as MarketRef | undefined);
}

// ---- global bind listener ----

const confirmByToast = (prompt: string) =>
  new Promise<boolean>((resolve) => {
    toast.warning(prompt, {
      duration: Infinity,
      action: { label: "Confirm", onClick: () => resolve(true) },
      cancel: { label: "Cancel", onClick: () => resolve(false) },
      onDismiss: () => resolve(false),
    });
  });

async function runBind(command: string, market: MarketRef | undefined) {
  const out = await runCli(command, { market, confirm: confirmByToast });
  toast[out.ok ? "success" : "error"](`${command}: ${out.text}`);
}

/** Ignored while typing or with a dialog open; trading hotkeys win a shared combo. */
function onBindKey(e: KeyboardEvent) {
  if (e.repeat || isModalOpen()) return;
  const combo = keyCombo(e);
  if (!combo || actionForCombo(useSettings.getState().hotkeys, combo)) return;
  const market = focusedMarket(useBoards.getState());
  const command = commandForCombo(useCli.getState().binds, combo, market?.symbol);
  if (!command || blockedByTyping(e.target)) return;
  e.preventDefault();
  void runBind(command, market);
}

/** Several mounted popovers still attach one listener, so a key never trades twice. */
let listeners = 0;

export function useCliBinds() {
  useEffect(() => {
    if (listeners++ === 0) window.addEventListener("keydown", onBindKey);
    return () => {
      if (--listeners === 0) window.removeEventListener("keydown", onBindKey);
    };
  }, []);
}

// ---- popover ----

type PopoverProps = { open: boolean; onOpenChange: (open: boolean) => void; children: ReactNode };

/** Opens under `children` (the menu that offers it). */
export function HotkeysPopover({ open, onOpenChange, children }: PopoverProps) {
  const anchor = useRef<HTMLDivElement>(null);
  const restoreFocus = () => {
    if (document.activeElement === document.body) anchor.current?.querySelector("button")?.focus();
  };
  useCliBinds();
  const focusedSymbol = useBoards((s) => focusedMarket(s)?.symbol);
  const markets = useMarket((s) => s.markets);
  const perpSymbols = useMemo(() => [...new Set(markets.filter((m) => m.kind === "perp").map((m) => m.symbol))], [markets]);
  const [picked, setPicked] = useState<string | null>(null);
  const symbol = picked ?? focusedSymbol ?? perpSymbols[0] ?? FALLBACK_SYMBOL;
  const symbols = perpSymbols.includes(symbol) ? perpSymbols : [symbol, ...perpSymbols];

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverAnchor asChild>
        <div ref={anchor}>{children}</div>
      </PopoverAnchor>
      <PopoverContent align="end" aria-label="Hotkeys" onCloseAutoFocus={restoreFocus} className="w-[380px] gap-3 p-3">
        <div className="flex items-center gap-2">
          <span className="mr-auto text-[13px] font-medium">Hotkeys</span>
          <Select value={symbol} onValueChange={setPicked}>
            <SelectTrigger size="sm" aria-label="Symbol" className="tabular-nums">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {symbols.map((s) => (
                <SelectItem key={s} value={s} className="tabular-nums">
                  {s}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <AccountSelect />
        </div>
        <Tabs defaultValue="binds">
          <TabsList variant="line">
            <TabsTrigger value="binds">Binds</TabsTrigger>
            <TabsTrigger value="variables">Variables</TabsTrigger>
            <TabsTrigger value="aliases">Aliases</TabsTrigger>
          </TabsList>
          <TabsContent value="binds">
            <Tabs defaultValue="global">
              <TabsList className="h-7">
                <TabsTrigger value="global" className="text-[12px]">
                  Global
                </TabsTrigger>
                <TabsTrigger value="symbol" className="text-[12px]">
                  {symbol}
                </TabsTrigger>
              </TabsList>
              <TabsContent value="global">
                <BindsPanel scope="global" symbol={symbol} />
              </TabsContent>
              <TabsContent value="symbol">
                <BindsPanel scope="symbol" symbol={symbol} />
              </TabsContent>
            </Tabs>
          </TabsContent>
          <TabsContent value="variables">
            <NamedList kind="variables" />
          </TabsContent>
          <TabsContent value="aliases">
            <NamedList kind="aliases" />
          </TabsContent>
        </Tabs>
      </PopoverContent>
    </Popover>
  );
}

function AccountSelect() {
  const wallets = useAccount((s) => s.wallet.wallets);
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const pick = (id: string) => {
    const to = wallets.find((w) => w.id === id);
    if (to) void switchWallet(to);
  };
  return (
    <Select value={wallets.find((w) => w.pubkey === pubkey)?.id ?? NO_WALLET} onValueChange={pick}>
      <SelectTrigger size="sm" aria-label="Account" className="tabular-nums">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {!pubkey && <SelectItem value={NO_WALLET}>No wallet</SelectItem>}
        {wallets.map((w) => (
          <SelectItem key={w.id} value={w.id} className="tabular-nums">
            {w.name} · {shortKey(w.pubkey)}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function BindsPanel({ scope, symbol }: { scope: BindScope; symbol: string }) {
  const binds = useCli((s) => (scope === "global" ? s.binds.global : s.binds.symbol[symbol])) ?? [];
  const remove = (combo: string) => useCli.getState().removeBind(scope, symbol, combo);
  return (
    <div className="flex flex-col gap-2 pt-2">
      {binds.length === 0 ? (
        <p className={EMPTY}>No binds yet. Record a key and type a CLI command.</p>
      ) : (
        <ul className={LIST}>
          {binds.map((b) => (
            <li key={b.combo} className={ROW}>
              <kbd className="min-w-10 tabular-nums text-[11px] text-muted-foreground">{formatCombo(b.combo)}</kbd>
              <span className="min-w-0 flex-1 truncate font-mono">{b.command}</span>
              <RemoveButton label={`Remove bind ${formatCombo(b.combo)}`} onClick={() => remove(b.combo)} />
            </li>
          ))}
        </ul>
      )}
      <BindForm scope={scope} symbol={symbol} />
    </div>
  );
}

/** Why `command` can't be saved (alias / variable expansion + grammar), or null. */
function commandProblem(command: string): string | null {
  const { variables, aliases } = useCli.getState();
  const expanded = expand(command, { variables, aliases });
  if (!expanded.ok) return expanded.error;
  const parsed = parse(expanded.value);
  return parsed.ok ? null : parsed.error;
}

function BindForm({ scope, symbol }: { scope: BindScope; symbol: string }) {
  const [combo, setCombo] = useState<string | null>(null);
  const [recording, setRecording] = useState(false);
  const [command, setCommand] = useState("");
  const [error, setError] = useState<string | null>(null);

  const problemFor = (next: string) =>
    bindProblem(next, { hotkeys: useSettings.getState().hotkeys, binds: useCli.getState().binds, scope, symbol });

  function record(e: ReactKeyboardEvent<HTMLButtonElement>) {
    if (!recording) return;
    e.preventDefault();
    const next = keyCombo(e.nativeEvent);
    if (!next) return;
    setRecording(false);
    setCombo(next);
    setError(problemFor(next));
  }

  function save() {
    if (!combo) return setError("Record a key first");
    const bind: CliBind = { combo, command: command.trim() };
    const problem = problemFor(combo) ?? commandProblem(bind.command);
    if (problem) return setError(problem);
    useCli.getState().addBind(scope, symbol, bind);
    setCombo(null);
    setCommand("");
    setError(null);
  }

  return (
    <div className="flex flex-col gap-1">
      <form
        className="flex items-center gap-1.5"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <Button
          type="button"
          size="sm"
          variant="secondary"
          onClick={() => setRecording(true)}
          onKeyDown={record}
          onBlur={() => setRecording(false)}
          aria-label={combo ? `Key ${formatCombo(combo)}, click to record another` : "Record a key"}
          className={cn("min-w-20 tabular-nums", recording && "ring-2 ring-ring")}
        >
          {recording ? "Press keys…" : combo ? formatCombo(combo) : "Record key"}
        </Button>
        <Input
          value={command}
          onChange={(e) => setCommand(e.target.value)}
          placeholder="buy @size"
          aria-label="CLI command"
          spellCheck={false}
          className="h-7 font-mono text-[12px]"
        />
        <Button type="submit" size="sm">
          Add
        </Button>
      </form>
      {error && <p className="text-[11px] text-neg">{error}</p>}
    </div>
  );
}

const NAMED = {
  variables: { empty: "No variables yet. Set one in the CLI: set @size 0.5", prefix: "@" },
  aliases: { empty: "No aliases yet. Add one in the CLI: alias long buy @size", prefix: "" },
} as const;

function NamedList({ kind }: { kind: keyof typeof NAMED }) {
  const entries = Object.entries(useCli((s) => s[kind]));
  const { empty, prefix } = NAMED[kind];
  const remove = (name: string) => (kind === "variables" ? useCli.getState().removeVariable(name) : useCli.getState().removeAlias(name));
  if (entries.length === 0) return <p className={EMPTY}>{empty}</p>;
  return (
    <ul className={cn(LIST, "pt-2")}>
      {entries.map(([name, value]) => (
        <li key={name} className={ROW}>
          <span className="font-mono text-muted-foreground">
            {prefix}
            {name}
          </span>
          <span className="min-w-0 flex-1 truncate font-mono">{value}</span>
          <RemoveButton label={`Remove ${prefix}${name}`} onClick={() => remove(name)} />
        </li>
      ))}
    </ul>
  );
}

function RemoveButton({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <Button type="button" size="icon-xs" variant="ghost" aria-label={label} onClick={onClick}>
      <IconX />
    </Button>
  );
}
