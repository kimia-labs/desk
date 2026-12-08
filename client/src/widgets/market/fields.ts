import type { Ticker } from "@/model";

const HOURS_PER_YEAR = 24 * 365;

/** Hourly funding fraction → APR fraction. */
export const fundingApr = (hourly?: number) => (hourly === undefined ? undefined : hourly * HOURS_PER_YEAR);

/** Venue's published settlement time; else the top of the next hour (Phoenix publishes none). */
export function nextFundingAt(ticker: Ticker, now: number) {
  if (ticker.nextFundingAt !== undefined) return ticker.nextFundingAt;
  const next = new Date(now);
  next.setMinutes(60, 0, 0);
  return next.getTime();
}
