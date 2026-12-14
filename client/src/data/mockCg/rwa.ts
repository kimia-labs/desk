import type { DataSource } from "../source";
import { addr } from "./tokens";

export const rwa: Pick<DataSource, "rwa"> = {
  rwa: async () => [
    { rwaId: "tesla-xstock", name: "Tesla xStock", assetType: "stock", mint: addr("SynthTs1aX"), tokenSymbol: "TSLAx", issuer: "Backed", tokenPriceUsd: 252.6, refPriceUsd: 251.9, refSource: "phoenix", premium: 0.00278, marketOpen: true, liquidityUsd: 1_400_000, volume24hUsd: 610_000 },
    { rwaId: "gold", name: "Tether Gold", assetType: "commodity", mint: addr("SynthXAUt"), tokenSymbol: "XAUt", tokenPriceUsd: 2_651, refPriceUsd: 2_648, refSource: "cg_index", premium: 0.00113, liquidityUsd: 820_000 },
  ],
};
