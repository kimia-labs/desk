import type { SendPreview, WalletToken } from "@/gen";
import { shortKey } from "@/lib/format";
import type { ErrorDto } from "@/model";
import { marketById } from "@/store/market";

export const USDC_MINT = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
/** Value of the SOL choice; the source takes null for it. */
export const SOL = "SOL";

export const sendName = (asset: string) => (asset === SOL ? SOL : asset === USDC_MINT ? "USDC" : (marketById(`solana:${asset}`)?.name ?? shortKey(asset)));

/** What the wallet can send: SOL, USDC, then its other tokens. */
export const sendAssets = (tokens: WalletToken[] | null) => [SOL, USDC_MINT, ...(tokens ?? []).map((t) => t.mint).filter((m) => m !== USDC_MINT)];

/** The address in groups of four, to compare by eye. */
export const inGroups = (address: string) => address.match(/.{1,4}/g) ?? [];

export const askText = (p: SendPreview) => `Send ${p.amount} ${sendName(p.mint ?? SOL)} to ${p.to}`;

export type SendStep = "form" | "review" | "sending" | "done" | "failed" | "unknown";

/** Failure of a send → next step. An unknown result never offers another try. */
export function stepAfterSend(e: ErrorDto): { step: SendStep; message: string } {
  if (e.kind === "unknown") return { step: "unknown", message: "Solana hasn't confirmed it. It may have gone through, so don't send it again. Desk keeps checking and tells you." };
  // every other refusal comes before the send, or from Solana itself: nothing moved
  return { step: "failed", message: e.message };
}
