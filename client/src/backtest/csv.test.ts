import { expect, test } from "bun:test";
import { parseCsv, sortRows } from "./csv";

test("parses quoted commas, escaped quotes, newlines and CRLF", () => {
  const { columns, rows } = parseCsv('name,price\r\n"a, b",1.5\n"say ""hi""",2\n"two\nlines",\n');
  expect(columns).toEqual(["name", "price"]);
  expect(rows).toEqual([["a, b", "1.5"], ['say "hi"', "2"], ["two\nlines", ""]]);
  expect(parseCsv("")).toEqual({ columns: [], rows: [] });
  expect(parseCsv("a,b").rows).toEqual([]); // header only, no trailing newline
});

test("sorts numbers numerically, text alphabetically, blanks last either way", () => {
  const rows = [["10"], [""], ["9"], ["-1.5"], ["2e1"]];
  expect(sortRows(rows, 0, false).map((r) => r[0])).toEqual(["-1.5", "9", "10", "2e1", ""]);
  expect(sortRows(rows, 0, true).map((r) => r[0])).toEqual(["2e1", "10", "9", "-1.5", ""]);
  expect(sortRows([["b"], ["a"], ["c"]], 0, false).map((r) => r[0])).toEqual(["a", "b", "c"]);
});
