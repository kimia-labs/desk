import type { OwnMove, TransferKind, VenueTransfers } from "@/gen";
import { shortKey } from "@/lib/format";
import type { Venue } from "@/model";

export type TransferRow = {
  id: string;
  at: number;
  /** null: a send from the wallet */
  venue: Venue | null;
  kind: TransferKind | "send";
  asset: string;
  /** positive: into the venue account; negative: out of it, or out of the wallet */
  amount: number;
  usd: number | null;
  to: string | null;
  status: "done" | "waiting" | "failed";
  /** in words, for the table */
  said: string;
  note: string | null;
  tx: string | null;
};

/** A venue books a move a little after Desk sent it; its clock may run a little behind. */
const BOOKED_BEFORE_MS = 120_000;
const BOOKED_AFTER_MS = 6 * 3_600_000;
/** Some venues book a withdrawal with their fee (Pacifica: 1 USDC). */
const WITHDRAW_FEE = 1.01;

/** The venue's list plus what Desk recorded itself, newest first; one line for a move that is in both. */
export function transferRows(venues: VenueTransfers[], own: OwnMove[]): TransferRow[] {
  const open = new Set(own);
  const listed = venues.flatMap(({ venue, transfers }) =>
    transfers.map((t, i): TransferRow => {
      const isSame = (m: OwnMove) => {
        if (m.venue !== venue || m.kind !== t.kind || m.asset !== t.asset || m.status === "failed") return false;
        if (t.tx !== null && m.tx !== null) return t.tx === m.tx;
        const off = Math.abs(Math.abs(t.amount) - m.amount);
        return off <= (t.kind === "withdrawal" ? WITHDRAW_FEE : 1e-6) && t.at >= m.at - BOOKED_BEFORE_MS && t.at <= m.at + BOOKED_AFTER_MS;
      };
      const [match] = [...open].filter(isSame).sort((a, b) => Math.abs(a.at - t.at) - Math.abs(b.at - t.at));
      if (match) open.delete(match);
      return { id: `${venue}-${t.tx ?? t.at}-${i}`, at: t.at, venue, kind: t.kind, asset: t.asset, amount: t.amount, usd: t.usd, to: null, status: "done", said: "Done", note: null, tx: t.tx ?? match?.tx ?? null };
    }),
  );
  return [...listed, ...[...open].map(ownRow)].sort((a, b) => b.at - a.at);
}

function ownRow(m: OwnMove): TransferRow {
  const isIn = m.kind === "deposit";
  const row = { id: m.id, at: m.at, venue: m.venue, kind: m.kind, asset: m.asset, amount: isIn ? m.amount : -m.amount, usd: null, to: m.to, note: m.note, tx: m.tx };
  if (m.status === "failed") return { ...row, status: "failed", said: "Failed, nothing moved" };
  if (m.status === "sent") return { ...row, status: "waiting", said: "Not confirmed yet" };
  if (m.kind === "send") return { ...row, status: "done", said: "Done" };
  return { ...row, status: "waiting", said: m.tx ? "On Solana, not in the venue's list yet" : "Accepted, not in the venue's list yet" };
}

export const KIND_LABEL: Record<TransferRow["kind"], string> = { deposit: "Deposit", withdrawal: "Withdrawal", internal: "Between accounts", send: "Send" };

/** "SOL", "USDC", or a shortened mint. */
export const assetName = (asset: string) => (asset.length > 12 ? shortKey(asset) : asset);

export function explorerUrl({ venue, tx }: Pick<TransferRow, "venue" | "tx">): string | null {
  if (!tx) return null;
  return venue === "hyperliquid" ? `https://app.hyperliquid.xyz/explorer/tx/${tx}` : `https://solscan.io/tx/${tx}`;
}
