import { isDesktopSource, source } from "@/data/source";
import { confirmSensitive, confirmWith } from "@/lib/sensitive";
import { usesTouchId } from "@/lib/walletAuth";
import { canTrade, useAccount } from "@/store/account";
import type { OrderRequest, Venue } from "@/model";
import { useSession } from "@/store/session";

/** Every-trade mode with a password: the signer wants the password again for each send. */
export const asksPasswordPerSend = () =>
  canTrade(useAccount.getState().wallet) && useSession.getState().mode.mode !== "session" && !(isDesktopSource(source) && usesTouchId(useAccount.getState().wallet));

/**
 * Gate before signing. Resolves true when the action may go ahead.
 * - Trades in session mode: one unlock (Touch ID or password), later trades pass straight through.
 * - Trades in every-trade mode, and `always` actions (withdraw, approve, claim): fresh proof each time.
 *   The desktop signer shows the native Touch ID itself when it's on; otherwise the confirm dialog
 *   gets the password (or mock Touch ID) and grants a single-use approval.
 * - `orders`: every order this one click sends, so that approval covers all of them and nothing else.
 */
export function authorize(reason: string, { always = false, orders }: { always?: boolean; orders?: [Venue, OrderRequest][] } = {}): Promise<boolean> {
  const { wallet } = useAccount.getState();
  // nothing to unlock or approve: the signer rejects watch-only / no wallet itself
  if (!canTrade(wallet)) return Promise.resolve(true);
  const isSessionTrade = !always && useSession.getState().mode.mode === "session";
  if (isSessionTrade) return useSession.getState().ensureUnlocked();
  if (isDesktopSource(source) && usesTouchId(wallet)) return Promise.resolve(true);
  if (orders) return confirmWith(reason, (password) => source.confirmOrders(orders, password)).then((r) => r !== null);
  return confirmSensitive(reason);
}
