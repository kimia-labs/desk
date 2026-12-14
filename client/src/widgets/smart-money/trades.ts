import type { WalletTrade } from "@/model";

const touches = (t: WalletTrade, mint: string) => t.fromMint === mint || t.toMint === mint;

/** Sells of `mint` after `since` (unix s) whose tx is not in `seen`. */
export const devSells = (trades: WalletTrade[], mint: string, since: number, seen: ReadonlySet<string>) =>
  trades.filter((t) => t.kind === "sell" && t.fromMint === mint && t.at > since && !seen.has(t.tx));

/** Trades of `mint` across wallets, newest first. */
export const tradesOf = (pages: WalletTrade[][], mint: string) =>
  pages
    .flat()
    .filter((t) => touches(t, mint))
    .sort((a, b) => b.at - a.at);
