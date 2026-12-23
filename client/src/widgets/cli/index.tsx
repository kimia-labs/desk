import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { WidgetEmpty } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { COMMAND_WORDS, USAGE, tokenize } from "@/lib/cli/parser";
import { runCli, type CliContext } from "@/lib/cli/run";
import { cn } from "@/lib/utils";
import type { Market, MarketRef } from "@/model";
import { useCli } from "@/store/cli";
import { findMarket, spotTicker } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef };
type Entry = { id: number; kind: "input" | "ok" | "error" | "ask"; text: string };

const LOG_LIMIT = 200;
const IDLE_HINT = "help lists commands · ↑↓ history · Tab completes";
const CONFIRM_HINT = "y sends it, anything else cancels";
const ENTRY_TONE: Record<Entry["kind"], string> = {
  input: "text-foreground",
  ok: "text-muted-foreground",
  error: "text-neg",
  ask: "text-warn",
};

const matchingWords = (head: string) => COMMAND_WORDS.filter((w) => w.startsWith(head));

/** Usage of the command (or alias) being typed. */
function hintFor(input: string, aliases: Record<string, string>): string {
  const head = tokenize(input)[0]?.toLowerCase();
  if (!head) return IDLE_HINT;
  if (aliases[head] !== undefined) return `${head} → ${aliases[head]}`;
  const usages = matchingWords(head).map((w) => USAGE[w]);
  return usages.length > 0 ? usages.join("  ·  ") : `Unknown command "${head}"`;
}

/** Tab: a lone partial command word with one match becomes that word. */
function completed(input: string): string | null {
  const tokens = tokenize(input);
  if (tokens.length !== 1 || input.endsWith(" ")) return null;
  const matches = matchingWords(tokens[0].toLowerCase());
  return matches.length === 1 ? `${matches[0]} ` : null;
}

function Cli({ market }: { market: Market }) {
  useSubs([tickerSub(market), { type: "book", venue: market.venue, symbol: market.symbol, depth: 1 }]);
  const history = useCli((s) => s.history);
  const aliases = useCli((s) => s.aliases);
  const [input, setInput] = useState("");
  const [log, setLog] = useState<Entry[]>([]);
  /** index into history while browsing with ↑/↓, null when editing a fresh line */
  const [browsing, setBrowsing] = useState<number | null>(null);
  const [answer, setAnswer] = useState<((yes: boolean) => void) | null>(null);
  const nextId = useRef(0);
  const logBox = useRef<HTMLDivElement>(null);

  // not scrollIntoView: it also scrolls the board, and newer Chrome returns a promise from it
  useEffect(() => void logBox.current?.scrollTo(0, logBox.current.scrollHeight), [log]);
  // an unanswered review would hold the CLI's in-flight lock forever
  useEffect(() => () => answer?.(false), [answer]);

  const print = (kind: Entry["kind"], text: string) =>
    setLog((l) => [...l, { id: nextId.current++, kind, text }].slice(-LOG_LIMIT));

  const ctx: CliContext = {
    market,
    confirm: (prompt) =>
      new Promise((resolve) => {
        print("ask", `${prompt}. Type y to confirm.`);
        setAnswer(() => resolve);
      }),
  };

  async function run(line: string) {
    useCli.getState().pushHistory(line);
    try {
      const out = await runCli(line, ctx);
      print(out.ok ? "ok" : "error", out.text);
    } catch (e) {
      print("error", e instanceof Error ? e.message : String(e));
    }
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    const line = input.trim();
    setInput("");
    setBrowsing(null);
    if (!line) return;
    print("input", line);
    if (!answer) return void run(line);
    answer(line.toLowerCase() === "y");
    setAnswer(null);
  }

  function browse(step: -1 | 1) {
    if (history.length === 0) return;
    const from = browsing ?? history.length;
    const to = Math.min(history.length, Math.max(0, from + step));
    setBrowsing(to === history.length ? null : to);
    setInput(history[to] ?? "");
  }

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      return browse(e.key === "ArrowUp" ? -1 : 1);
    }
    if (e.key !== "Tab") return;
    const next = completed(input);
    if (next === null) return;
    e.preventDefault();
    setInput(next);
  }

  return (
    <div className="flex h-full flex-col font-mono text-[12px]">
      <div ref={logBox} role="log" aria-label="CLI output" className="min-h-0 flex-1 overflow-auto px-3 py-2">
        {log.map((entry) => (
          <p key={entry.id} className={cn("whitespace-pre-wrap break-words", ENTRY_TONE[entry.kind])}>
            {entry.kind === "input" ? `> ${entry.text}` : entry.text}
          </p>
        ))}
      </div>
      <form onSubmit={submit} className="border-t border-line px-3 py-2">
        <label className="flex items-center gap-2">
          <span className="text-muted-foreground" aria-hidden>
            {market.kind === "spot" ? spotTicker(market) : market.symbol} &gt;
          </span>
          <input
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={onKeyDown}
            aria-label="CLI command"
            placeholder={answer ? "y / n" : "buy 0.5"}
            spellCheck={false}
            autoComplete="off"
            className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-faint"
          />
        </label>
        <p className="truncate pt-1 text-[11px] text-faint">{answer ? CONFIRM_HINT : hintFor(input, aliases)}</p>
      </form>
    </div>
  );
}

const cli: WidgetModule<Config> = {
  type: "cli",
  title: "CLI",
  group: "Tools",
  usesMarket: true,
  supports: (m) => (m.kind === "perp" ? true : "Perps only"),
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" } },
  defaultSize: { w: 4, h: 8 },
  minSize: { w: 3, h: 4 },
  Settings: () => (
    <p className="text-[12px] text-muted-foreground">
      Trades the linked market through the same checks, review and Touch ID as the Order ticket. Type help for commands.
    </p>
  ),
  View: ({ market }) => {
    const resolved = market.venue === "merged" ? undefined : findMarket(market);
    if (!resolved) return <WidgetEmpty message="Pick a single-venue market to trade." />;
    if (resolved.kind === "prediction") return <WidgetEmpty message="Perps only. Link a perp market to use the CLI." />;
    return <Cli market={resolved} />;
  },
};

export default cli;
