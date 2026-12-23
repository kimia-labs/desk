import { CoinIcon } from "@/components/market";
import { marketById } from "@/store/market";

/** Coins whose logo is found by name. Keyed by mint: anyone can launch another token called FARTCOIN. */
const LOGO_NAME: Record<string, string> = {
  So11111111111111111111111111111111111111112: "SOL",
  EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v: "USDC",
  Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB: "USDT",
  "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump": "FARTCOIN",
  DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263: "BONK",
  EKpQGSJtjMFqKZ9KQanSqYXRcF8fBopzLHYxdM65zcjm: "WIF",
  JUPyiwrYJFskUPiHa7hkeR8VUtAeFoSYbKedZNsDvCN: "JUP",
};

/** Solana token logo; a letter when the mint isn't known. */
export function TokenIcon({ mint, symbol, size = 16, className = "mr-1.5 inline-flex align-middle" }: { mint: string; symbol: string; size?: number; className?: string }) {
  const image = marketById(`solana:${mint}`)?.image;
  const name = LOGO_NAME[mint];
  return <CoinIcon symbol={name ?? symbol} src={image ?? (name ? undefined : "")} size={size} className={className} />;
}
