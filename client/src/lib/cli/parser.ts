// CLI grammar (ui-brief-3 CLI widget). Pure: text in, command or error out. Variables and
// aliases are expanded before this runs (resolve.ts).

export type CliSide = "buy" | "sell";
/** `0.5` = base units, `$100` = USD notional. */
export type CliSize = { unit: "base" | "usd"; value: number };

export type CliCommand =
  | { type: "order"; side: CliSide; size: CliSize; price?: number; /** post-only at the best price of its own side */ isAtBest?: true }
  | { type: "scale"; side: CliSide; size: CliSize; from: number; to: number; count: number }
  | { type: "chase"; side: CliSide; size: CliSize }
  | { type: "twap"; side: CliSide; size: CliSize; minutes: number }
  /** symbol undefined = the CLI's current market */
  | { type: "cancel"; scope: "all" } | { type: "cancel"; scope: "last" } | { type: "cancel"; scope: "symbol"; symbol?: string }
  /** 0 < fraction ≤ 1 */
  | { type: "close"; fraction: number }
  /** stop-loss to the entry price */
  | { type: "breakeven" }
  | { type: "set"; name: string; value: string }
  | { type: "alias"; name: string; body: string }
  | { type: "help" };

export type Parsed<T> = { ok: true; value: T } | { ok: false; error: string };

export class CliError extends Error {}

export const USAGE = {
  buy: "buy <size|$usd> [price]",
  sell: "sell <size|$usd> [price]",
  bid: "bid <size|$usd>",
  ask: "ask <size|$usd>",
  scale: "scale <buy|sell> <size|$usd> <from> <to> <count>",
  chase: "chase <buy|sell> <size|$usd>",
  twap: "twap <buy|sell> <size|$usd> <minutes>",
  cancel: "cancel [last|all|<symbol>]",
  close: "close [<pct>%]",
  breakeven: "breakeven",
  set: "set @<name> <value>",
  alias: "alias <name> <command…>",
  help: "help",
} as const;

export type CommandWord = keyof typeof USAGE;
export const COMMAND_WORDS = Object.keys(USAGE) as CommandWord[];
export const HELP_TEXT = Object.values(USAGE).join("\n");

const VARIABLE_NAME = /^@([a-z_]\w*)$/i;
const ALIAS_NAME = /^[a-z][\w-]*$/i;
const FULL_PERCENT = 100;

export const isCommandWord = (word: string): word is CommandWord => (COMMAND_WORDS as string[]).includes(word);
export const tokenize = (line: string) => line.trim().split(/\s+/).filter(Boolean);

function expectArgs(word: CommandWord, args: string[], min: number, max = min) {
  if (args.length > max) throw new CliError(`Unexpected "${args[max]}". Usage: ${USAGE[word]}`);
  if (args.length < min) throw new CliError(`Missing arguments. Usage: ${USAGE[word]}`);
}

function positive(token: string, what: string): number {
  const n = Number(token);
  if (token === "" || !Number.isFinite(n) || n <= 0) throw new CliError(`Bad ${what} "${token}": expected a positive number`);
  return n;
}

function wholeCount(token: string): number {
  const n = positive(token, "count");
  if (!Number.isInteger(n)) throw new CliError(`Bad count "${token}": expected a whole number`);
  return n;
}

function sideOf(token: string): CliSide {
  const side = token.toLowerCase();
  if (side !== "buy" && side !== "sell") throw new CliError(`Bad side "${token}": expected buy or sell`);
  return side;
}

function sizeOf(token: string): CliSize {
  if (token.startsWith("$")) return { unit: "usd", value: positive(token.slice(1), "size") };
  return { unit: "base", value: positive(token, "size") };
}

function fractionOf(token: string): number {
  const pct = positive(token.replace(/%$/, ""), "percent");
  if (pct > FULL_PERCENT) throw new CliError(`Bad percent "${token}": at most 100%`);
  return pct / FULL_PERCENT;
}

function parseSet(args: string[]): CliCommand {
  if (args.length < 2) throw new CliError(`Missing arguments. Usage: ${USAGE.set}`);
  const [nameToken, ...value] = args;
  const name = nameToken.match(VARIABLE_NAME)?.[1];
  if (!name) throw new CliError(`Bad variable "${nameToken}": expected @name (letters, digits, _)`);
  return { type: "set", name: name.toLowerCase(), value: value.join(" ") };
}

function parseAlias(args: string[]): CliCommand {
  if (args.length < 2) throw new CliError(`Missing arguments. Usage: ${USAGE.alias}`);
  const [name, ...body] = args;
  if (!ALIAS_NAME.test(name)) throw new CliError(`Bad alias name "${name}": start with a letter`);
  if (isCommandWord(name.toLowerCase())) throw new CliError(`"${name}" is a built-in command`);
  return { type: "alias", name: name.toLowerCase(), body: body.join(" ") };
}

function parseCancel(args: string[]): CliCommand {
  expectArgs("cancel", args, 0, 1);
  if (args.length === 0) return { type: "cancel", scope: "symbol" };
  const scope = args[0].toLowerCase();
  if (scope === "all" || scope === "last") return { type: "cancel", scope };
  return { type: "cancel", scope: "symbol", symbol: args[0].toUpperCase() };
}

function parseWords(word: CommandWord, args: string[]): CliCommand {
  switch (word) {
    case "buy":
    case "sell":
      expectArgs(word, args, 1, 2);
      return { type: "order", side: word, size: sizeOf(args[0]), ...(args[1] !== undefined && { price: positive(args[1], "price") }) };
    case "bid":
    case "ask":
      expectArgs(word, args, 1);
      return { type: "order", side: word === "bid" ? "buy" : "sell", size: sizeOf(args[0]), isAtBest: true };
    case "breakeven":
      expectArgs(word, args, 0);
      return { type: "breakeven" };
    case "scale":
      expectArgs(word, args, 5);
      return { type: "scale", side: sideOf(args[0]), size: sizeOf(args[1]), from: positive(args[2], "price"), to: positive(args[3], "price"), count: wholeCount(args[4]) };
    case "chase":
      expectArgs(word, args, 2);
      return { type: "chase", side: sideOf(args[0]), size: sizeOf(args[1]) };
    case "twap":
      expectArgs(word, args, 3);
      return { type: "twap", side: sideOf(args[0]), size: sizeOf(args[1]), minutes: positive(args[2], "minutes") };
    case "cancel":
      return parseCancel(args);
    case "close":
      expectArgs(word, args, 0, 1);
      return { type: "close", fraction: args[0] === undefined ? 1 : fractionOf(args[0]) };
    case "set":
      return parseSet(args);
    case "alias":
      return parseAlias(args);
    case "help":
      expectArgs(word, args, 0);
      return { type: "help" };
  }
}

export function parse(line: string): Parsed<CliCommand> {
  const [head, ...args] = tokenize(line);
  if (!head) return { ok: false, error: "Type a command. help lists them." };
  const word = head.toLowerCase();
  if (!isCommandWord(word)) return { ok: false, error: `Unknown command "${head}". Type help.` };
  try {
    return { ok: true, value: parseWords(word, args) };
  } catch (e) {
    if (e instanceof CliError) return { ok: false, error: e.message };
    throw e;
  }
}
