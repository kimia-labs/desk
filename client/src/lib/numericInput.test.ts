import { expect, test } from "bun:test";
import { cleanNumeric, rangeError } from "@/lib/numericInput";

test("cleanNumeric rejects letters, exponents and repeated signs or points", () => {
  for (const bad of ["abc", "1a", "1e5", "+1", "--1", "-1", "1.2.3", "1-"]) expect(cleanNumeric(bad)).toBeNull();
});

test("cleanNumeric keeps valid and partial numbers", () => {
  expect(cleanNumeric("")).toBe("");
  expect(cleanNumeric("12")).toBe("12");
  expect(cleanNumeric("12.")).toBe("12.");
  expect(cleanNumeric(".5")).toBe("0.5");
});

test("cleanNumeric strips pasted separators", () => {
  expect(cleanNumeric("1,000.50")).toBe("1000.50");
  expect(cleanNumeric(" 2 500 ")).toBe("2500");
});

test("cleanNumeric never drops a comma silently", () => {
  expect(cleanNumeric("0,5")).toBe("0.5");
  expect(cleanNumeric("12,")).toBe("12.");
  expect(cleanNumeric("1,000,000")).toBe("1000000");
  expect(cleanNumeric("1,000")).toBeNull();
  expect(cleanNumeric("1.5,0")).toBeNull();
});

test("cleanNumeric cuts extra decimals and honours whole-number fields", () => {
  expect(cleanNumeric("1.23456", { decimals: 2 })).toBe("1.23");
  expect(cleanNumeric("1.5", { decimals: 0 })).toBeNull();
  expect(cleanNumeric("15", { decimals: 0 })).toBe("15");
});

test("cleanNumeric allows one leading minus only when asked", () => {
  expect(cleanNumeric("-", { allowNegative: true })).toBe("-");
  expect(cleanNumeric("-.5", { allowNegative: true })).toBe("-0.5");
  expect(cleanNumeric("--1", { allowNegative: true })).toBeNull();
});

test("rangeError flags complete values outside min/max only", () => {
  expect(rangeError("150", { max: 100 })).toBe("Must be at most 100");
  expect(rangeError("0", { min: 1 })).toBe("Must be at least 1");
  expect(rangeError("", { min: 1 })).toBeUndefined();
  expect(rangeError("5.", { max: 1 })).toBeUndefined();
});
