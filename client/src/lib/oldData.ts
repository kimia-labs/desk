import { create } from "zustand";

// CoinGecko answers the server sent from its cache because the credits are out (header `x-desk-old`).

/** `/v1/cg` path of each old answer: when new data comes (unix ms). */
type OldStore = Record<string, { until: number }>;

export const useOld = create<OldStore>()(() => ({}));
const oldBodies = new WeakSet<object>();

/** Notes whether a CoinGecko answer is old; a new answer for the same path clears the note. */
export function noteAge(path: string, body: unknown, headers: Headers, now = Date.now()) {
  if (!headers.has("x-desk-old")) {
    if (path in useOld.getState()) useOld.setState(({ [path]: _, ...rest }) => rest, true);
    return;
  }
  if (typeof body === "object" && body !== null) oldBodies.add(body);
  useOld.setState({ [path]: { until: now + Number(headers.get("retry-after") ?? 0) * 1000 } });
}

/** True for an answer that came from the server's old data. */
export const isOld = (body: object) => oldBodies.has(body);

/** "at 14:05" today, "on 1 Jan, 05:30" later, "in a moment" within a minute. */
export function whenText(at: number, now = Date.now()): string {
  if (at - now < 60_000) return "in a moment";
  const time = new Date(at).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (new Date(at).toDateString() === new Date(now).toDateString()) return `at ${time}`;
  return `on ${new Date(at).toLocaleDateString("en-GB", { day: "numeric", month: "short" })}, ${time}`;
}

/** Notice for CoinGecko widgets while any answer is old, else null. */
export function oldNotice(old: OldStore, now = Date.now()): string | null {
  const live = Object.values(old).filter((o) => o.until > now);
  if (!live.length) return null;
  return `Some data is old. New data ${whenText(Math.max(...live.map((o) => o.until)), now)}`;
}

export const useOldNotice = (now: number) => useOld((s) => oldNotice(s, now));
