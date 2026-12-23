import type { OwnMove, Transfer } from "@/gen";
import type { Venue } from "@/model";
import { toErrorDto, type DataSource } from "./source";

type Wrapped = "phoenixFunds" | "pacificaDeposit" | "pacificaWithdraw" | "ownTransfers" | "venueTransfers";

/** Desk's own moves; mockSend adds the sends. */
export const moves: OwnMove[] = [];

/** What transfers.rs records, for the browser preview: in memory, lost on reload. */
export function transfers(source: DataSource, wallet: () => string | null, earlier: Transfer[]): Pick<DataSource, Wrapped> {
  const { phoenixFunds, pacificaDeposit, pacificaWithdraw } = source;
  async function recorded<T extends string | void>(kind: "deposit" | "withdrawal", venue: Venue, asset: string, amount: string, run: () => Promise<T>): Promise<T> {
    const move: OwnMove = { id: crypto.randomUUID(), owner: wallet() ?? "", kind, venue, asset, amount: Number(amount), to: null, at: Date.now(), status: "sent", tx: null, note: null, lastValid: null };
    moves.unshift(move);
    try {
      const tx = await run();
      Object.assign(move, { status: "done", tx: tx ?? null });
      return tx;
    } catch (e) {
      const { kind: why, message } = toErrorDto(e);
      if (why === "signer") moves.splice(moves.indexOf(move), 1);
      else Object.assign(move, { status: why === "unknown" ? "sent" : "failed", note: message });
      throw e;
    }
  }
  const own = () => moves.filter((m) => m.owner === wallet()).map((m) => ({ ...m }));
  const booked = (venue: Venue): Transfer[] =>
    own()
      .filter((m) => m.venue === venue && m.status === "done")
      .map((m) => {
        const amount = m.kind === "deposit" ? m.amount : -m.amount;
        return { kind: m.kind === "deposit" ? "deposit" : "withdrawal", asset: m.asset, amount, usd: amount, at: m.at + 5_000, tx: venue === "phoenix" ? m.tx : null };
      });
  return {
    phoenixFunds: (direction, asset, amount) => recorded(direction === "deposit" ? "deposit" : "withdrawal", "phoenix", asset, amount, () => phoenixFunds(direction, asset, amount)),
    pacificaDeposit: (amount) => recorded("deposit", "pacifica", "USDC", amount, () => pacificaDeposit(amount)),
    pacificaWithdraw: (amount) => recorded("withdrawal", "pacifica", "USDC", amount, () => pacificaWithdraw(amount)),
    ownTransfers: async () => own(),
    venueTransfers: async () => (["phoenix", "pacifica", "hyperliquid"] as const).map((venue) => ({ venue, from: 0, problem: null, transfers: [...booked(venue), ...(venue === "pacifica" ? earlier : [])] })),
  };
}
