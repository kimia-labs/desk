import { expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { EMPTY_TPSL, TpslSection, type TpslDraft } from "./TpslSection";

const collapsed = (draft: Partial<TpslDraft>) =>
  renderToStaticMarkup(
    createElement(TpslSection, { id: "t", draft: { ...EMPTY_TPSL, ...draft }, onChange: () => {}, entry: 100, side: "long", decimals: 2, errors: {} }),
  );

test("a collapsed section names the exits it still sends", () => {
  const html = collapsed({ tp: { mode: "price", trigger: "120", limit: "" }, sl: { mode: "pct", trigger: "5", limit: "" } });
  expect(html).toContain("TP 120 · SL 5%");
  expect(collapsed({ sl: { mode: "price", trigger: "", limit: "94" } })).toContain("SL: no trigger");
  expect(collapsed({})).not.toContain("SL ");
});
