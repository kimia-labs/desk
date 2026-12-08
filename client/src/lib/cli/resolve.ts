import { tokenize, type Parsed } from "./parser";

// Alias and @variable expansion, run on a line before parse(). Pure.

export type CliScope = { variables: Record<string, string>; aliases: Record<string, string> };

/** set / alias keep their text as typed: the definition stores @names, they resolve when used. */
const DEFINING = new Set(["set", "alias"]);
const VARIABLE_REF = /@([a-z_]\w*)/gi;

/**
 * First word an alias → its body, then the rest of the line appended. One level only (an alias body
 * naming another alias is not expanded again), so aliases can't loop.
 */
export function expand(line: string, scope: CliScope): Parsed<string> {
  const tokens = tokenize(line);
  const head = tokens[0]?.toLowerCase();
  if (head === undefined || DEFINING.has(head)) return { ok: true, value: tokens.join(" ") };
  const alias = scope.aliases[head];
  const words = alias === undefined ? tokens : [...tokenize(alias), ...tokens.slice(1)];
  const missing = words.join(" ").match(VARIABLE_REF)?.find((ref) => scope.variables[ref.slice(1).toLowerCase()] === undefined);
  if (missing) return { ok: false, error: `Unknown variable "${missing}". Set it first: set ${missing} <value>` };
  return { ok: true, value: words.join(" ").replace(VARIABLE_REF, (_, name: string) => scope.variables[name.toLowerCase()]) };
}
