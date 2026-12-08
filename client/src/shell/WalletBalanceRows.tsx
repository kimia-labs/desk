import { useEffect } from "react";
import { CoinIcon } from "@/components/market";
import { formatNumber, formatUsd } from "@/lib/format";
import { refreshWalletBalances, useAccount } from "@/store/account";
import { BALANCE_MASK } from "@/shell/navClasses";

const SOL_DECIMALS = 4;
const NONE = "—";

/** Wallet's own on-chain SOL / USDC (not venue equity), from the shared poll; refreshed on open. */
export function WalletBalanceRows({ isHidden }: { isHidden: boolean }) {
  const balances = useAccount((s) => s.walletBalances);
  useEffect(() => void refreshWalletBalances(), []);
  const show = (text: string) => (balances === null ? NONE : isHidden ? BALANCE_MASK : text);
  return (
    <div aria-busy={balances === null}>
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
