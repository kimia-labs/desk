import { afterEach, expect, test } from "bun:test";
import type { Market } from "@/model";
import { useMarket } from "@/store/market";
import { coinLogoUrls } from "./coinLogos";

const before = useMarket.getState().markets;
afterEach(() => useMarket.setState({ markets: before }));

test("Phoenix's own logo first, then the public ones", () => {
  useMarket.setState({ markets: [{ id: "phoenix:TSLA", image: "https://phoenixcdn.trade/t.svg" } as Market] });
  expect(coinLogoUrls("TSLA")).toEqual([
    "https://phoenixcdn.trade/t.svg",
    "https://app.hyperliquid.xyz/coins/TSLA.svg",
    "https://app.pacifica.fi/imgs/tokens/TSLA.svg",
  ]);
});

test("1000-unit coins use the plain coin's logo; KORU is not one", () => {
  expect(coinLogoUrls("kBONK")[0]).toBe("https://app.hyperliquid.xyz/coins/BONK.svg");
  expect(coinLogoUrls("KORU")[0]).toBe("https://app.hyperliquid.xyz/coins/KORU.svg");
});

test("an unknown token never borrows a logo by name", () => {
  expect(coinLogoUrls("FARTCOIN", "")).toEqual([]);
  expect(coinLogoUrls("FARTCOIN", "https://x/y.png")).toEqual(["https://x/y.png"]);
});
