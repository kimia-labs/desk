import { beforeAll, beforeEach, expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MARKETS } from "@/mock/catalog";
import type { Position } from "@/model";

// The persisted stores read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const sources = await import("@/data/source");
const { useAccount } = await import("@/store/account");
const { lockKey, useFlights } = await import("@/store/flights");
const { TooltipProvider } = await import("@/components/ui/tooltip");
const { BracketForm } = await import("./BracketForm");
const { OcoExitForm } = await import("./OcoExitForm");

const market = MARKETS.find((m) => m.id === "pacifica:SOL")!;
const flight = { clientId: "c1", venue: "pacifica" as const, phase: "checking" as const, since: 0, describe: "Bracket Long 1 SOL", requested: 1, formatPrice: String };

// A static render reads each store's initial state, so what a test sets has to go there too.
const render = (form: typeof BracketForm | typeof OcoExitForm) => {
  for (const store of [useAccount, useFlights]) Object.assign(store.getInitialState(), store.getState());
  return renderToStaticMarkup(createElement(TooltipProvider, null, createElement(form, { id: "w", market })));
};

beforeAll(async () => {
  await sources.initSource("mock");
  await sources.source.walletCreate("test password 123", true).catch(() => {});
  const desk = await sources.source.desk();
  const position: Position = { venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 0.123, entry: 150, mark: 150, uPnl: 0, margin: 5, equityUsd: 5 };
  useAccount.setState({ wallet: { ...useAccount.getState().wallet, kind: "local", pubkey: "walletA" } as never, desk: { ...desk, venues: desk.venues.map((v) => ({ ...v, positions: v.venue === "pacifica" ? [position] : [] })) } });
});
beforeEach(() => useFlights.setState({ locks: {} }));

test("a bracket form that comes back on screen still shows the unconfirmed order", () => {
  expect(render(BracketForm)).not.toContain("Waiting for the venue");
  useFlights.setState({ locks: { [lockKey("w:bracket", "walletA")]: { wallet: "walletA", flight, isChecking: false } } });
  const html = render(BracketForm);
  expect(html).toContain("Waiting for the venue");
  expect(html).toContain("Not confirmed yet. Don&#x27;t place it again.");
});

test("an exit form that comes back on screen is still sending", () => {
  expect(render(OcoExitForm)).toContain("Set TP + SL");
  useFlights.setState({ locks: { [lockKey("w:exit", "walletA")]: { wallet: "walletA", flight: null, isChecking: false } } });
  expect(render(OcoExitForm)).toContain("Setting…");
});
