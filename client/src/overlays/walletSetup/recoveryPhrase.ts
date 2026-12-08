export const CONFIRM_WORD_COUNT = 3;

export const phraseWords = (phrase: string) => phrase.trim().split(/\s+/);

/** `count` distinct 0-based positions out of `total`, ascending. */
export function pickConfirmPositions(total: number, count = CONFIRM_WORD_COUNT, random = Math.random): number[] {
  const pool = Array.from({ length: total }, (_, i) => i);
  for (let i = pool.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [pool[i], pool[j]] = [pool[j], pool[i]];
  }
  return pool.slice(0, count).sort((a, b) => a - b);
}

const normalizeWord = (word: string) => word.trim().toLowerCase();

export const wordMatches = (typed: string, expected: string) => normalizeWord(typed) === normalizeWord(expected);

/** A typed word that can no longer become the expected one. */
export const wordIsWrong = (typed: string, expected: string) =>
  normalizeWord(typed) !== "" && !normalizeWord(expected).startsWith(normalizeWord(typed));

/** Import accepts a 12/24-word phrase or a base58 private key (keypair or seed). */
export function secretShapeError(secret: string): string | undefined {
  const s = secret.trim();
  const wordCount = s.split(/\s+/).length;
  if (wordCount === 12 || wordCount === 24) return undefined;
  if (/^[1-9A-HJ-NP-Za-km-z]{43,88}$/.test(s)) return undefined;
  return "Enter a 12 or 24 word recovery phrase, or a base58 private key.";
}
