import type { DataSource } from "../source";
import { addr } from "./tokens";

export const launch: Pick<DataSource, "launches" | "launchScores"> = {
  launches: async () => {
    const now = Math.floor(Date.now() / 1000);
    return [
      { kind: "launchpad_new", mint: addr("MockPumpMint"), name: "Mock Pump", symbol: "MOCKPUMP", pool: addr("PumpCurvePoo"), dex: "pump-fun", at: now - 60 },
      { kind: "launchpad_graduated", mint: addr("GradMint"), symbol: "GRAD", pool: addr("GradSwapPoo"), fromPool: addr("GradCurvePoo"), dex: "pumpswap", at: now - 300 },
      { kind: "dex_new", mint: addr("NewDexMint"), symbol: "NEWDEX", pool: addr("NewDexPoo"), dex: "meteora", at: now - 900 },
    ];
  },
  launchScores: async (mints) => mints.map((mint) => ({ mint, gtScore: mint === addr("MockPumpMint") ? 12 : 64, isNsfw: false })),
};
