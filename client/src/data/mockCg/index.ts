import type { DataSource, DevCgState } from "../source";
import { deriv } from "./deriv";
import { graduating } from "./graduating";
import { holders } from "./holders";
import { launch } from "./launch";
import { lp } from "./lp";
import { news } from "./news";
import { ohlcv } from "./ohlcv";
import { rwa } from "./rwa";
import { safety } from "./safety";
import { sector } from "./sector";
import { spot } from "./spot";
import { tokens } from "./tokens";
import { trending } from "./trending";
import { wallets } from "./wallets";
import { whale } from "./whale";

// One file per slice (mirrors server/src/coingecko/routes); the Dev tab's switch drives every
// CoinGecko method at once so widgets can show loading, empty and coingecko_off states.

const LATENCY_MS = 250;

let state: DevCgState = "data";
export const setCgState = (s: DevCgState) => {
  state = s;
};

const cg = { ...tokens, ...wallets, ...ohlcv, ...safety, ...deriv, ...whale, ...launch, ...graduating, ...holders, ...rwa, ...sector, ...news, ...trending };

const gate =
  <A extends unknown[], T>(fn: (...args: A) => Promise<T>) =>
  async (...args: A): Promise<T> => {
    if (state === "loading") return new Promise<never>(() => {});
    await new Promise((r) => setTimeout(r, LATENCY_MS));
    if (state === "off") throw { kind: "rejected", code: "coingecko_off", message: "CoinGecko is off on this server" };
    const value = await fn(...args);
    if (state === "data") return value;
    if (Array.isArray(value)) return [] as T;
    throw { kind: "rejected", code: "not_found", message: "nothing found" };
  };

type CgMethods = typeof cg & Pick<DataSource, "cgStatus">;

export const mockCg: CgMethods & typeof spot & typeof lp = {
  ...(Object.fromEntries(Object.entries(cg).map(([k, fn]) => [k, gate(fn as (...a: unknown[]) => Promise<unknown>)])) as typeof cg),
  cgStatus: async () => (state === "off" ? { status: "off" } : { status: "ok", spentToday: 1_240, budgetToday: 16_000 }),
  ...spot,
  ...lp,
};
