import { useCallback, useEffect, useState } from "react";
import { IconRefresh } from "@tabler/icons-react";
import { CoinIcon } from "@/components/market";
import { source } from "@/data/source";
import { formatNumber, formatUsd } from "@/lib/format";
import type { WalletBalances } from "@/model";
import { BALANCE_MASK } from "@/shell/navClasses";

/** One RPC call; the menu is open for seconds, so 30 s keeps it fresh without hammering. */
const REFRESH_MS = 30_000;
const SOL_DECIMALS = 4;
const NONE = "—";

type State = { status: "loading" } | { status: "ready"; balances: WalletBalances } | { status: "error" };

/** Wallet's own on-chain SOL / USDC (not venue equity). Mounted only while the account menu is open. */
export function WalletBalanceRows({ isHidden }: { isHidden: boolean }) {
  const [state, setState] = useState<State>({ status: "loading" });

  const load = useCallback(() => {
    source.walletBalances().then(
      (balances) => setState({ status: "ready", balances }),
      () => setState({ status: "error" }),
    );
  }, []);

  useEffect(() => {
    load();
    const id = setInterval(load, REFRESH_MS);
    return () => clearInterval(id);
  }, [load]);

  if (state.status === "error") return <BalanceError onRetry={load} />;
  const balances = state.status === "ready" ? state.balances : undefined;
  const show = (text: string) => (balances === undefined ? NONE : isHidden ? BALANCE_MASK : text);
  return (
    <div aria-busy={balances === undefined}>
      <BalanceRow symbol="SOL" value={show(`${formatNumber(balances?.sol ?? 0, SOL_DECIMALS)} SOL`)} />
      <BalanceRow symbol="USDC" value={show(formatUsd(balances?.usdc ?? 0))} />
    </div>
  );
}

function BalanceRow({ symbol, value }: { symbol: string; value: string }) {
  return (
    <div className="flex items-center gap-2 px-2 py-1 text-[12px]">
      <CoinIcon symbol={symbol} size={14} />
      {symbol}
      <span className="ml-auto font-mono tabular-nums">{value}</span>
    </div>
  );
}

function BalanceError({ onRetry }: { onRetry: () => void }) {
  return (
    <div className="flex items-center gap-2 px-2 py-1 text-[12px] text-muted-foreground">
      Balance unavailable
      <button
        type="button"
        onClick={(e) => {
          e.preventDefault();
          onRetry();
        }}
        aria-label="Retry wallet balance"
        className="ml-auto rounded p-0.5 hover:bg-panel-2 hover:text-foreground"
      >
        <IconRefresh className="h-3.5 w-3.5" aria-hidden />
      </button>
    </div>
  );
}
