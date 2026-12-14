import type { JournalEntry, OrderResult } from "@/model";

// Placeholder: slice #72 fills in the logic behind these signatures.

/** Known at submit, before the order leaves: the pre-trade prices the execution report measures against. */
export type SubmitNote = Pick<JournalEntry, "venue" | "market" | "side" | "preMid" | "preMark" | "quote">;

export function noteSubmit(_clientId: string, _note: SubmitNote): void {}

/** A filled result (ticket order or spot swap), joined with its note by `clientId`. */
export function record(_result: OrderResult): void {}
