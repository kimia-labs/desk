import { expect, test } from "bun:test";
import { DEFAULT_HOTKEYS } from "@/lib/hotkeys";
import type { CliBinds } from "@/store/cli";
import { bindProblem, commandForCombo } from "./binds";
import { parse } from "./parser";
import { expand } from "./resolve";

const value = (line: string) => {
  const r = parse(line);
  if (!r.ok) throw new Error(r.error);
  return r.value;
};
const error = (line: string) => {
  const r = parse(line);
  if (r.ok) throw new Error(`parsed: ${JSON.stringify(r.value)}`);
  return r.error;
};

test("buy / sell: base or $usd size, optional limit price", () => {
  expect(value("buy 0.5")).toEqual({ type: "order", side: "buy", size: { unit: "base", value: 0.5 } });
  expect(value("SELL $250 151.2")).toEqual({ type: "order", side: "sell", size: { unit: "usd", value: 250 }, price: 151.2 });
  expect(value("  buy   1  ")).toEqual({ type: "order", side: "buy", size: { unit: "base", value: 1 } });
});

test("scale, chase, twap", () => {
  expect(value("scale buy 2 140 150 5")).toEqual({ type: "scale", side: "buy", size: { unit: "base", value: 2 }, from: 140, to: 150, count: 5 });
  expect(value("chase sell $100")).toEqual({ type: "chase", side: "sell", size: { unit: "usd", value: 100 } });
  expect(value("twap buy 3 30")).toEqual({ type: "twap", side: "buy", size: { unit: "base", value: 3 }, minutes: 30 });
});

test("cancel and close", () => {
  expect(value("cancel")).toEqual({ type: "cancel", scope: "symbol" });
  expect(value("cancel all")).toEqual({ type: "cancel", scope: "all" });
  expect(value("cancel btc")).toEqual({ type: "cancel", scope: "symbol", symbol: "BTC" });
  expect(value("close")).toEqual({ type: "close", fraction: 1 });
  expect(value("close 25%")).toEqual({ type: "close", fraction: 0.25 });
  expect(value("close 50")).toEqual({ type: "close", fraction: 0.5 });
});

test("set, alias, help", () => {
  expect(value("set @Size 0.5")).toEqual({ type: "set", name: "size", value: "0.5" });
  expect(value("alias Long buy @size")).toEqual({ type: "alias", name: "long", body: "buy @size" });
  expect(value("help")).toEqual({ type: "help" });
});

test("errors name the offending token", () => {
  expect(error("")).toContain("Type a command");
  expect(error("bye 1")).toContain('"bye"');
  expect(error("buy abc")).toBe('Bad size "abc": expected a positive number');
  expect(error("buy $")).toContain('Bad size ""');
  expect(error("buy -1")).toContain('"-1"');
  expect(error("buy 1 0")).toBe('Bad price "0": expected a positive number');
  expect(error("buy 1 2 3")).toBe('Unexpected "3". Usage: buy <size|$usd> [price]');
  expect(error("buy")).toContain("Missing arguments");
  expect(error("scale up 1 2 3 4")).toBe('Bad side "up": expected buy or sell');
  expect(error("scale buy 1 2 3 4.5")).toBe('Bad count "4.5": expected a whole number');
  expect(error("twap buy 1")).toContain("Usage: twap");
  expect(error("close 150%")).toBe('Bad percent "150%": at most 100%');
  expect(error("cancel a b")).toContain('Unexpected "b"');
  expect(error("set size 1")).toContain('Bad variable "size"');
  expect(error("set @size")).toContain("Missing arguments");
  expect(error("alias buy sell 1")).toBe('"buy" is a built-in command');
  expect(error("alias 9x buy 1")).toContain('Bad alias name "9x"');
  expect(error("help me")).toContain('Unexpected "me"');
});

const scope = { variables: { size: "0.5", px: "150" }, aliases: { long: "buy @size", ladder: "scale buy @size" } };
const expanded = (line: string) => {
  const r = expand(line, scope);
  return r.ok ? r.value : `error: ${r.error}`;
};

test("expand: variables anywhere in a token, aliases with trailing args", () => {
  expect(expanded("buy @size @px")).toBe("buy 0.5 150");
  expect(expanded("buy $@px")).toBe("buy $150");
  expect(expanded("long")).toBe("buy 0.5");
  expect(expanded("LONG 151")).toBe("buy 0.5 151");
  expect(expanded("ladder 140 150 5")).toBe("scale buy 0.5 140 150 5");
  expect(expanded("buy @nope")).toBe('error: Unknown variable "@nope". Set it first: set @nope <value>');
});

test("expand: definitions keep @names literal", () => {
  expect(expanded("set @x @size")).toBe("set @x @size");
  expect(expanded("alias short sell @size")).toBe("alias short sell @size");
});

test("expand: alias bodies aren't expanded twice (no loops)", () => {
  const loop = { variables: {}, aliases: { a: "b", b: "a" } };
  expect(expand("a", loop)).toEqual({ ok: true, value: "b" });
});

const binds: CliBinds = {
  global: [{ combo: "Ctrl+B", command: "buy 1" }],
  symbol: { SOL: [{ combo: "Ctrl+S", command: "sell 1" }], BTC: [{ combo: "Ctrl+B", command: "buy 0.01" }] },
};

test("bindProblem: trading hotkeys, modifier rules, existing binds", () => {
  const p = (combo: string, scope: "global" | "symbol" = "global", symbol = "SOL") => bindProblem(combo, { hotkeys: DEFAULT_HOTKEYS, binds, scope, symbol });
  expect(p("Shift+1")).toBe("⇧1 is already Buy size preset 1");
  expect(p("B")).toContain("Add ⇧, ⌥ or ⌃");
  expect(p("Meta+B")).toContain("reserved");
  expect(p("Ctrl+S")).toBe("⌃S is already bound");
  expect(p("Ctrl+S", "symbol", "BTC")).toBeNull();
  expect(p("Ctrl+B", "symbol", "ETH")).toBe("⌃B is already bound");
  expect(p("Ctrl+Alt+9")).toBeNull();
});

test("commandForCombo: symbol binds win over global", () => {
  expect(commandForCombo(binds, "Ctrl+B", "BTC")).toBe("buy 0.01");
  expect(commandForCombo(binds, "Ctrl+B", "SOL")).toBe("buy 1");
  expect(commandForCombo(binds, "Ctrl+S", undefined)).toBeUndefined();
});
