import { expect, test } from "bun:test";
import { newPasswordError, passwordStrength } from "@/lib/passwordStrength";

test("passwordStrength: short is very weak; variety and length raise it; repeats lower it", () => {
  expect(passwordStrength("a")).toBe(0);
  expect(passwordStrength("Ab1!")).toBe(0);
  expect(passwordStrength("abcdefghij")).toBe(1);
  expect(passwordStrength("abcdefGHij")).toBe(2);
  expect(passwordStrength("abcdeFGH12")).toBe(3);
  expect(passwordStrength("abcdeFGH12!xyzQRS")).toBe(4);
  expect(passwordStrength("aaaabbbbcc")).toBe(1);
});

test("newPasswordError: any non-empty password, and the confirm must match", () => {
  expect(newPasswordError("", "")).toBe("Enter a password");
  expect(newPasswordError("a", "a")).toBeUndefined();
  expect(newPasswordError("short", "shorx")).toBe("Passwords don't match");
});
