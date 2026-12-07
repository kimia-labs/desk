import { expect, test } from "bun:test";
import { formatCents, formatCompactUsd, formatPct, formatSignedUsd, formatUsd } from "./format";

test("signed values never rely on colour alone", () => {
  expect(formatPct(0.0076)).toBe("+0.76%");
  expect(formatPct(-0.01)).toBe("−1.00%");
  expect(formatSignedUsd(214.1)).toBe("+$214.10");
  expect(formatSignedUsd(-32)).toBe("−$32.00");
  expect(formatUsd(-5)).toBe("−$5.00");
});

test("compact and cents", () => {
  expect(formatCompactUsd(12480.22)).toBe("$12.5k");
  expect(formatCompactUsd(146_230_000)).toBe("$146.23M");
  expect(formatCents(0.42)).toBe("42¢");
  expect(formatCents(0.05)).toBe("5.0¢");
});
