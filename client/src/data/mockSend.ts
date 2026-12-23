import type { SendPreview } from "@/gen";
import { SOL_MINT } from "@/lib/risk/exposure";
import { USDC_MINT } from "@/lib/send";
import { moves } from "./mockTransfers";
import type { DataSource } from "./source";

const BASE58 = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const FEE_SOL = 0.000105;
const SOL_KEPT = 0.01;
const ACCOUNT_COST_SOL = 0.00203928;

type Deps = {
  wallet: () => string | null;
  funds: { sol: number; usdc: number };
  /** Touch ID or password, like the real signer */
  checkAuth: (password?: string) => void;
  fail: (kind: "rejected" | "signer", message: string) => never;
  newSignature: () => string;
};

/** send.rs for the browser preview: SOL and USDC move out of the mock wallet, other tokens only pretend to. */
export function sends(source: DataSource, { wallet, funds, checkAuth, fail, newSignature }: Deps): Pick<DataSource, "sendPrepare" | "sendApprove" | "sendFunds" | "spotBalance"> {
  const { spotBalance } = source;
  const prepared = new Map<string, SendPreview>();
  let approved: string | null = null;
  return {
    async sendPrepare(to, mint, amount) {
      const address = to.trim();
      if (!BASE58.test(address)) fail("rejected", "This is not a Solana address");
      if (address === wallet()) fail("rejected", "This is your own wallet");
      if (address === mint) fail("rejected", "This is the token's own address, not a wallet. Tokens sent there are lost");
      const has = mint === null ? funds.sol - SOL_KEPT : mint === USDC_MINT ? funds.usdc : Infinity;
      if (!(Number(amount) > 0)) fail("rejected", "Enter an amount");
      if (Number(amount) > has) fail("rejected", mint === null ? `You can send up to ${has} SOL. 0.01 SOL stays for fees` : "Not enough of this token in the wallet");
      const preview: SendPreview = { id: crypto.randomUUID(), to: address, mint, amount, networkFeeSol: FEE_SOL, accountCostSol: mint ? ACCOUNT_COST_SOL : 0, warnings: ["This address has never been used on Solana. That is normal for a new wallet, but check every character"] };
      prepared.set(preview.id, preview);
      return preview;
    },
    async sendApprove(id, password) {
      checkAuth(password);
      approved = id;
    },
    async sendFunds(id) {
      const p = prepared.get(id);
      prepared.delete(id);
      if (!p) return fail("rejected", "This took too long or was already sent. Check your transfers, then start again");
      if (approved !== id) fail("signer", "sending funds needs its own confirmation");
      approved = null;
      await new Promise((r) => setTimeout(r, 900));
      const amount = Number(p.amount);
      if (p.mint === null) funds.sol -= amount;
      if (p.mint === USDC_MINT) funds.usdc -= amount;
      funds.sol -= p.networkFeeSol + p.accountCostSol;
      const tx = newSignature();
      moves.unshift({ id, owner: wallet() ?? "", kind: "send", venue: null, asset: p.mint ?? "SOL", amount, to: p.to, at: Date.now(), status: "done", tx, note: null, lastValid: null });
      return tx;
    },
    async spotBalance(mint) {
      if (mint === SOL_MINT) return { amount: Math.max(0, funds.sol - SOL_KEPT).toFixed(9), decimals: 9 };
      return mint === USDC_MINT ? { amount: funds.usdc.toFixed(6), decimals: 6 } : spotBalance(mint);
    },
  };
}
