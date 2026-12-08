export const NOTES: { date: string; title: string }[] = [
  { date: "DEC 7, 2026", title: "Signing orders with a Secure Enclave key wrap and Touch ID" },
  { date: "DEC 6, 2026", title: "Never send an order twice: reconciling unknown outcomes" },
  { date: "DEC 5, 2026", title: "Merging orderbooks across Pacifica and Phoenix" },
  { date: "DEC 4, 2026", title: "Simulating every Jupiter Predict transaction before you sign" },
];

/** Brick colour pairs for the bands under the notes, one per note. */
export const NOTE_BANDS: [string, string][] = [
  ["#1d4ed8", "#f9a8d4"],
  ["#f9a8d4", "#ef1f3a"],
  ["#facc15", "#16a34a"],
  ["#16a34a", "#1d4ed8"],
];
