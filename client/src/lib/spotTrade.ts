import { toast } from "sonner";
import { create } from "zustand";
import { source, toErrorDto } from "@/data/source";
import type { OrderFrom, SpotOrderRequest } from "@/gen";
import type { OrderSide, SpotQuote } from "@/model";
import { formatNumber, formatUsd, shortKey } from "@/lib/format";
import { isOld } from "@/lib/oldData";
import { authorize } from "@/lib/touchId";
import { tookText } from "@/lib/trading";
import { refreshWalletBalances, refreshWalletTokens, useAccount } from "@/store/account";
import { noteSubmit, record, recordSwap, swapSide, useJournal } from "@/store/journal";
import { marketById } from "@/store/market";
import { useSettings } from "@/store/settings";
import { refreshSpotOrders } from "@/store/spotOrders";
import { buyBlock } from "@/widgets/token-safety/safety";

/** Hard limits live in Rust (client/src-tauri/src/spot.rs); these mirror them for the inputs. */
export const MAX_SLIPPAGE_BPS = 2_000;
export const MAX_PRIORITY_SOL = 0.05;
export const LAMPORTS_PER_SOL = 1e9;
/** Above this a sandwich bot can take real money. */
export const WARN_SLIPPAGE_BPS = 300;

/** Rust keeps this back (spot.rs): fees, and the rent of new token accounts. */
export const SOL_RESERVE = 0.01;
/** SOL a buy may spend. */
export const spendableSol = (sol: number, extraLamports: number) => Math.max(0, sol - SOL_RESERVE - extraLamports / LAMPORTS_PER_SOL);

export const MAX_QUICK_BUY_USD = 1_000;
/** A one-click buy nobody previews stops when it would lose more than this right away. */
const MAX_QUICK_COST_FRAC = 0.1;

type Token = { mint: string; ticker: string };

/** Signs and sends a quote with the user's priority fee, records it and toasts. False = not signed (unlock cancelled). */
async function swapQuote({ mint, ticker }: Token, side: OrderSide, quote: SpotQuote, refuseFreezable: boolean, from: OrderFrom): Promise<boolean> {
  if (!(await authorize(`${side} ${ticker}`))) return false;
  noteSubmit(quote.quoteId, { venue: "solana", market: { venue: "solana", symbol: mint }, side, preMark: quote.refPx, quote });
  const result = await source.spotSwap(quote.quoteId, useSettings.getState().spotFee, refuseFreezable, from);
  record(result);
  settled.add(quote.quoteId);
  void refreshWalletBalances();
  void refreshWalletTokens();
  toast.success(`${side === "buy" ? "Bought" : "Sold"} ${formatNumber(result.filledSize, 4)} ${ticker} @ ${formatUsd(result.avgPrice ?? quote.refPx, 6)}${tookText(result)}`);
  return true;
}

/** Swaps of this wallet that were sent and may still land. */
export const useUnconfirmedSwaps = create<{ waiting: number }>()(() => ({ waiting: 0 }));

/** Quote ids whose outcome is in the journal (or was nothing): Rust can forget them. */
const settled = new Set<string>();

/** Looks up swaps without a confirmed outcome, also from before a restart: journals the ones that landed, drops the ones that can't. */
export async function settleSwaps(): Promise<void> {
  const { pubkey } = useAccount.getState().wallet;
  // before the journal is loaded, a swap added to it would be overwritten
  if (!pubkey || !useJournal.persist.hasHydrated()) return;
  const done = [...settled];
  const checks = await source.spotUnconfirmed(done);
  done.forEach((id) => settled.delete(id));
  if (useAccount.getState().wallet.pubkey !== pubkey) return;
  for (const c of checks) {
    if (c.outcome === "pending") continue;
    const { side, mint } = swapSide(c.quote);
    const ticker = marketById(`solana:${mint}`)?.name ?? shortKey(mint);
    const verb = side === "buy" ? "Bought" : "Sold";
    // Rust tells about the ones it sent itself
    if (c.auto) recordSwap(c, pubkey);
    else if (c.outcome === "dropped") toast.info(`${side === "buy" ? "Buy" : "Sell"} of ${ticker} didn't go through. No tokens moved.`, { duration: Infinity });
    else if (recordSwap(c, pubkey)) toast.success(`Confirmed late: ${verb.toLowerCase()} ${formatNumber(c.result!.filledSize, 4)} ${ticker}`, { duration: Infinity });
    settled.add(c.quote.quoteId);
  }
  useUnconfirmedSwaps.setState({ waiting: checks.filter((c) => c.outcome === "pending").length });
  if (checks.some((c) => c.outcome === "filled")) {
    void refreshWalletBalances();
    void refreshWalletTokens();
  }
}

/** An unconfirmed swap may still fill, so it must not read as a failure to retry. */
function toastFailure(what: string, e: unknown) {
  const { kind, message } = toErrorDto(e);
  toast.error(kind === "unknown" ? `${what} not confirmed: ${message}. It may still fill: Desk keeps checking and tells you. Check the wallet before trying again.` : `${what} failed: ${message}`, { duration: Infinity });
}

export async function ticketSwap(token: Token, side: OrderSide, quote: SpotQuote): Promise<boolean> {
  try {
    return await swapQuote(token, side, quote, false, "ticket");
  } catch (e) {
    toastFailure("Swap", e);
    return false;
  }
}

/** Rests an order that Desk itself carries out. */
export async function placeSpotOrder(order: SpotOrderRequest): Promise<boolean> {
  try {
    if (!(await authorize(`order for ${order.ticker}`))) return false;
    await source.spotOrderPlace(order);
    await refreshSpotOrders();
    toast.success(`Order for ${order.ticker} is waiting at ${formatUsd(order.price, 8)}. Keep Desk open and unlocked.`);
    return true;
  } catch (e) {
    toast.error(`Order not placed: ${toErrorDto(e).message}`, { duration: Infinity });
    return false;
  }
}

/** Mints with a quick buy on its way, across every widget. */
const buying = new Set<string>();

/** One-click USDC buy from a feed row. Does nothing while off or while the same token is still being bought. */
export async function quickBuy(token: Token): Promise<void> {
  const { quickBuyUsd: usd, spotSlippageBps: slippageBps } = useSettings.getState();
  const { mint, ticker } = token;
  if (usd === null || buying.has(mint)) return;
  buying.add(mint);
  const refuse = (why: string) => void toast.error(`${ticker} not bought: ${why}. You can still trade it from the ticket.`);
  try {
    const usdc = useAccount.getState().walletBalances?.usdc;
    if (usdc !== undefined && usdc < usd) return void toast.error(`${ticker} not bought: the wallet has ${formatUsd(usdc)} USDC, quick buy is ${formatUsd(usd)}`);
    const safety = await source.tokenSafety(mint).catch(() => null);
    if (!safety) return refuse("its safety check didn't load");
    if (isOld(safety)) return refuse("its safety check is old");
    const block = buyBlock(safety);
    if (block) return refuse(block);
    const quote = await source.spotQuote({ mint, side: "buy", size: { unit: "usd", value: String(usd) }, slippageBps });
    if (!(quote.costUsd <= usd * MAX_QUICK_COST_FRAC)) return refuse(`it would lose ${formatUsd(quote.costUsd)} of ${formatUsd(usd)} right away`);
    await swapQuote(token, "buy", quote, true, "quick_buy");
  } catch (e) {
    toastFailure(`${ticker} quick buy`, e);
  } finally {
    buying.delete(mint);
  }
}

/** Share of an exact decimal balance; 100% is the balance itself, never rounded. */
export const shareOf = (amount: string, decimals: number, pct: number) => (pct === 100 ? amount : ((Number(amount) * pct) / 100).toFixed(decimals));
