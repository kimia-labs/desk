/** User decision: any non-empty password is allowed. Strength is advice, never a block. */
export type Strength = 0 | 1 | 2 | 3 | 4;
export const STRENGTH_LABEL: Record<Strength, string> = { 0: "Very weak", 1: "Weak", 2: "Fair", 3: "Good", 4: "Strong" };

const CHAR_CLASSES = [/[a-z]/, /[A-Z]/, /\d/, /[^A-Za-z0-9]/];
const REPEATS = /(.)\1{2,}/;
const SHORT = 8;
const LONG = 16;

// ponytail: heuristic (length + character variety), not zxcvbn; swap in a real estimator if the meter needs to be smarter
export function passwordStrength(password: string): Strength {
  if (password.length < SHORT) return 0;
  const variety = CHAR_CLASSES.filter((re) => re.test(password)).length;
  const lengthBonus = password.length >= LONG ? 1 : 0;
  const penalty = REPEATS.test(password) ? 1 : 0;
  return Math.max(1, Math.min(4, variety + lengthBonus - penalty)) as Strength;
}

/** Why a new password can't be used yet, or undefined when it can. */
export function newPasswordError(password: string, confirm: string): string | undefined {
  if (password.length === 0) return "Enter a password";
  if (password !== confirm) return "Passwords don't match";
  return undefined;
}
