import { expect, test } from "bun:test";
import type { ErrorDto } from "@/model";
import { cgErrorCopy } from "./WidgetStates";

const err = (e: Partial<ErrorDto>) => ({ kind: "rejected", message: "raw", ...e }) as ErrorDto;

test("CoinGecko errors read as next steps, unknown ones pass through", () => {
  expect(cgErrorCopy(err({ code: "coingecko_off" }))).toContain("Server");
  expect(cgErrorCopy(err({ kind: "rate_limited", retryAfterMs: 30_000 }))).toBe("CoinGecko credit limit reached. New data in a moment.");
  expect(cgErrorCopy(err({ kind: "rate_limited", retryAfterMs: 3 * 86_400_000 }))).toMatch(/New data on \d+ \w+, \d\d:\d\d\.$/);
  expect(cgErrorCopy(err({ code: "not_built" }))).toBe("Coming soon.");
  expect(cgErrorCopy(err({ kind: "network", message: "Data server unreachable" }))).toBe("Data server unreachable");
});
