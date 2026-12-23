import { expect, test } from "bun:test";
import { authErrorText, authFailure, needsMigration, usesTouchId } from "@/lib/walletAuth";
import type { WalletStatus } from "@/model";

const status = (patch: Partial<WalletStatus>): WalletStatus => ({ kind: "key", wallets: [], storage: "file", passwordSet: true, touchId: false, ...patch });

test("authFailure: maps signer messages, prefixed or not", () => {
  expect(authFailure("cancelled")).toBe("cancelled");
  expect(authFailure("signer: password required")).toBe("password_required");
  expect(authFailure("wrong password")).toBe("wrong_password");
  expect(authFailure("network down")).toBe("other");
});

test("authErrorText: wrong password is friendly, others pass through", () => {
  expect(authErrorText("wrong password")).toBe("Wrong password");
  expect(authErrorText("disk full")).toBe("disk full");
});

test("usesTouchId: file wallet with Touch ID on, or any Keychain wallet", () => {
  expect(usesTouchId(status({}))).toBe(false);
  expect(usesTouchId(status({ touchId: true }))).toBe(true);
  expect(usesTouchId(status({ storage: "keychain", passwordSet: false }))).toBe(true);
});

test("needsMigration: only a signing Keychain wallet", () => {
  expect(needsMigration(status({ storage: "keychain" }))).toBe(true);
  expect(needsMigration(status({ storage: "keychain", kind: "watch_only" }))).toBe(false);
  expect(needsMigration(status({ storage: "keychain", kind: "none" }))).toBe(false);
  expect(needsMigration(status({}))).toBe(false);
});
