import { expect, test } from "bun:test";
import { ErrorBoundary } from "./ErrorBoundary";

test("a crash stays until retry, and another market clears it", () => {
  const props = { resetKey: "SOL", fallback: () => null, children: null };
  const crashed = { failed: true, resetKey: "SOL" };
  expect(ErrorBoundary.getDerivedStateFromError()).toEqual({ failed: true });
  expect(ErrorBoundary.getDerivedStateFromProps(props, crashed)).toBeNull();
  expect(ErrorBoundary.getDerivedStateFromProps({ ...props, resetKey: "BTC" }, crashed)).toEqual({ failed: false, resetKey: "BTC" });
});
