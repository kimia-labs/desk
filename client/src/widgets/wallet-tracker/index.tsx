import { TokenIcon } from "@/components/TokenIcon";
import { CoinGeckoLogo } from "@/components/CoinGecko";
import { useReducer, useState } from "react";
import { Input } from "@/components/ui/input";
import { source } from "@/data/source";
import { formatCompactUsd, formatTimeAgo, formatUsd, shortKey } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import type { WidgetModule } from "@/widgets/types";

type Config = { address?: string };

/** 3 credits a poll: holdings, PnL, trades. */
const POLL_MS = 300_000;
const BASE58_ADDRESS = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const PRIVACY = "The address goes to CoinGecko through your desk server. Track public wallets only.";

function Wallet({ address }: { address: string }) {
  const now = useNow();
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const poll = usePoll(
    () => Promise.all([source.walletHoldings(address), source.walletPnl(address), source.walletTrades(address)]),
    POLL_MS,
    [address, attempt],
  );
  if (!poll.data) {
    if (!poll.error) return <WidgetLoading />;
    if (poll.error.code === "not_found") return <WidgetEmpty message={cgErrorCopy(poll.error)} />;
    return <WidgetError message={cgErrorCopy(poll.error)} onRetry={retry} />;
  }
  const [holdings, pnl, trades] = poll.data;
  const symbol = new Map(holdings.rows.map((h) => [h.mint, h.symbol]));
  const token = (mint: string) => (
    <>
      <TokenIcon mint={mint} symbol={symbol.get(mint) ?? mint} />
      {symbol.get(mint) ?? shortKey(mint)}
    </>
  );
  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <div className="flex items-center gap-3 border-b border-line px-3 py-2">
        <span className="font-mono">{shortKey(address)}</span>
        <span className="ml-auto">{holdings.totalValueUsd === undefined ? "" : formatUsd(holdings.totalValueUsd)}</span>
      </div>
      <div className="flex gap-3 border-b border-line px-3 py-1.5">
        <span className="text-muted-foreground">PnL (all-time, <span className="whitespace-nowrap"><CoinGeckoLogo className="mr-1 align-[-2px]" />CoinGecko)</span></span>
        <span className={cn("tabular-nums", pnl.realizedUsd < 0 ? "text-neg" : "text-pos")}>{formatCompactUsd(pnl.realizedUsd)} realized</span>
        <span className="tabular-nums">{formatCompactUsd(pnl.unrealizedUsd)} unrealized</span>
      </div>
      {holdings.rows.map((h) => (
        <div key={h.mint} className="flex items-center gap-2 px-3 py-1">
          <span className="min-w-0 flex-1 truncate"><TokenIcon mint={h.mint} symbol={h.symbol} />{h.symbol}</span>
          <span className="tabular-nums">{h.valueUsd === undefined ? "" : formatCompactUsd(h.valueUsd)}</span>
        </div>
      ))}
      <div className="border-t border-line px-3 pt-2 pb-1 text-muted-foreground">Trades</div>
      {trades.rows.length === 0 && <p className="px-3 py-1 text-muted-foreground">No recent trades.</p>}
      {trades.rows.map((t) => (
        <div key={t.tx} className="flex items-center gap-2 px-3 py-1">
          <span className={cn("w-[4ch] capitalize", t.kind === "buy" ? "text-pos" : "text-neg")}>{t.kind}</span>
          <span className="min-w-0 flex-1 truncate">{token(t.kind === "buy" ? t.toMint : t.fromMint)}</span>
          <span className="tabular-nums">{formatCompactUsd(t.usd)}</span>
          <span className="w-[5ch] text-right tabular-nums text-muted-foreground">{formatTimeAgo(t.at * 1000, now)}</span>
        </div>
      ))}
      <p className="mt-auto px-3 py-2 text-[10px] text-muted-foreground">{PRIVACY}</p>
    </div>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  const [draft, setDraft] = useState(config.address ?? "");
  const ok = draft === "" || BASE58_ADDRESS.test(draft);
  return (
    <div className="flex flex-col gap-2 text-[12px]">
      <Input
        value={draft}
        placeholder="Solana wallet address"
        aria-label="Wallet address"
        aria-invalid={!ok}
        onChange={(e) => {
          const v = e.target.value.trim();
          setDraft(v);
          if (v === "" || BASE58_ADDRESS.test(v)) onChange({ address: v || undefined });
        }}
      />
      <p className="text-muted-foreground">{PRIVACY}</p>
    </div>
  );
}

const walletTracker: WidgetModule<Config> = {
  type: "wallet-tracker",
  title: "Wallet tracker",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings,
  View: ({ config }) => (config.address ? <Wallet address={config.address} /> : <WidgetEmpty message="Set a wallet address in this widget's settings." />),
  group: "Tools",
  usesMarket: false,
  dataBy: "coingecko",
};

export default walletTracker;
