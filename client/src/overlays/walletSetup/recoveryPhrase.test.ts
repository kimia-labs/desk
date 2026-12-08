import { describe, expect, test } from "bun:test";
import { pickConfirmPositions, secretShapeError, wordIsWrong, wordMatches } from "./recoveryPhrase";

describe("pickConfirmPositions", () => {
  test("3 distinct sorted positions within range", () => {
    for (let run = 0; run < 200; run++) {
      const picks = pickConfirmPositions(12);
      expect(picks).toHaveLength(3);
      expect(new Set(picks).size).toBe(3);
      expect(picks).toEqual([...picks].sort((a, b) => a - b));
      expect(picks.every((p) => p >= 0 && p < 12)).toBe(true);
    }
  });

  test("uses the random source", () => {
    expect(pickConfirmPositions(12, 3, () => 0)).toEqual([1, 2, 3]);
    expect(pickConfirmPositions(12, 3, () => 0.999999)).toEqual([0, 1, 2]);
  });
});

describe("word checks", () => {
  test("match ignores case and surrounding space", () => {
    expect(wordMatches("  Apple ", "apple")).toBe(true);
    expect(wordMatches("appl", "apple")).toBe(false);
    expect(wordMatches("", "apple")).toBe(false);
  });

  test("wrong only once the prefix diverges", () => {
    expect(wordIsWrong("", "apple")).toBe(false);
    expect(wordIsWrong("Ap", "apple")).toBe(false);
    expect(wordIsWrong("apx", "apple")).toBe(true);
    expect(wordIsWrong("apples", "apple")).toBe(true);
  });
});

describe("secretShapeError", () => {
  test("accepts 12/24 words and base58 keys", () => {
    expect(secretShapeError(Array(12).fill("abandon").join(" "))).toBeUndefined();
    expect(secretShapeError(Array(24).fill("abandon").join("  "))).toBeUndefined();
    expect(secretShapeError("4".repeat(88))).toBeUndefined();
  });

  test("rejects other shapes", () => {
    expect(secretShapeError(Array(11).fill("abandon").join(" "))).toBeDefined();
    expect(secretShapeError("0OIl".repeat(20))).toBeDefined();
    expect(secretShapeError("")).toBeDefined();
  });
});
