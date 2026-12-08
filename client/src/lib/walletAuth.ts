import type { WalletStatus } from "@/model";

/** How a password / Touch ID attempt failed, from the signer's ErrorDto message. */
export type AuthFailure = "cancelled" | "password_required" | "wrong_password" | "other";

export function authFailure(message: string): AuthFailure {
  if (message.includes("cancelled")) return "cancelled";
  if (message.includes("password required")) return "password_required";
  if (message.includes("wrong password")) return "wrong_password";
  return "other";
}

/** Inline text under the password field; never echoes the password. */
export function authErrorText(message: string): string {
  return authFailure(message) === "wrong_password" ? "Wrong password" : message;
}

/** Touch ID opens the wallet: turned on for the file, or a Keychain wallet not moved yet. */
export const usesTouchId = (w: WalletStatus) => w.touchId || w.storage === "keychain";

/** Keychain wallet that can sign but has no password yet: offer the move into the encrypted file. */
export const needsMigration = (w: WalletStatus) => w.storage === "keychain" && w.kind === "key";
