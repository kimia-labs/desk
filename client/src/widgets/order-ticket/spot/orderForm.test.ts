import { beforeAll, expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { initSource, source } from "@/data/source";
import { FARTCOIN, overview } from "@/data/mockCg/tokens";
import { answerPanicAsks, runPanic } from "@/shell/PanicMenu";
import { useSession } from "@/store/session";
import { SpotOrderRows } from "./SpotOrders";
import { kindOf, orderLimits, typesFor } from "./orderForm";

beforeAll(() => initSource("mock"));

const place = (kind: "buy_below" | "sell_above" | "stop_loss", factor: number) =>
  source.spotOrderPlace({ mint: FARTCOIN, ticker: "FARTCOIN", kind, price: overview(FARTCOIN).priceUsd * factor, amount: "10", money: "usdc", slippageBps: 50, fee: { level: "off", maxLamports: 0 } });

test("a stop-loss is offered for sells only", () => {
  expect(typesFor("buy").map((t) => kindOf("buy", t.value))).toEqual(["buy_below", "buy_below"]);
  expect(typesFor("sell").map((t) => t.value)).toEqual(["market", "limit", "stop"]);
  expect(kindOf("sell", "stop")).toBe("stop_loss");
});

test("the form says when Desk can't act", () => {
  expect(orderLimits({ mode: "every_trade" })?.isBlocked).toBe(true);
  expect(orderLimits({ mode: "session", minutes: 30 })).toMatchObject({ isBlocked: false, text: expect.stringContaining("30 min") });
  expect(orderLimits({ mode: "session", minutes: null })).toBeNull();
});

test("orders past their price are refused; panic cancels the rest but stop-losses", async () => {
  await expect(place("buy_below", 1.1)).rejects.toMatchObject({ code: "spot_order" });
  const [buy, sell, stop] = [await place("buy_below", 0.9), await place("sell_above", 1.1), await place("stop_loss", 0.8)];
  // spot orders go before Desk asks for the unlock
  const stopAnswering = answerPanicAsks();
  const panic = runPanic("cancel");
  await Bun.sleep(10);
  await useSession.getState().finishUnlock(false);
  await panic;
  stopAnswering();
  const status = Object.fromEntries((await source.spotOrders()).map((o) => [o.id, o.status]));
  expect(status).toMatchObject({ [buy.id]: "cancelled", [sell.id]: "cancelled", [stop.id]: "waiting" });
  const html = renderToStaticMarkup(createElement(SpotOrderRows, { orders: await source.spotOrders() }));
  expect(html).toContain("Stop-loss FARTCOIN");
  expect(html).toContain("only while Desk is open and unlocked");
  await source.spotOrderCancel(stop.id);
  await expect(source.spotOrderCancel(stop.id)).rejects.toMatchObject({ code: "spot_order" });
});
