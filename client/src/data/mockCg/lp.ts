import type { DataSource } from "../source";
import { POOLS, addr } from "./tokens";

export const lp: Pick<DataSource, "lpPositions"> = {
  lpPositions: async () => [
    { protocol: "orca", pool: POOLS[1].address, positionId: addr("SynthPosition"), lowerPx: 0.7, upperPx: 0.95, inRange: true, amountBase: 1_200, amountQuote: 640, valueUsd: 1_625, feesUsd: 18.4, entryPx: 0.78, depositedUsd: 1_580, openedAt: Math.floor(Date.now() / 1000) - 9 * 86_400 },
  ],
};
