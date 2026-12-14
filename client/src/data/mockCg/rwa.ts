import type { DataSource } from "../source";
import { addr } from "./tokens";

export const rwa: Pick<DataSource, "rwa"> = {
  rwa: async () => [
    { rwaId: "tesla", name: "Tesla", assetType: "stock", mint: addr("XsTSLAx"), tokenSymbol: "TSLAx", issuer: "xStocks", tokenPriceUsd: 353.4, refPriceUsd: 352.5, refSource: "cg_index", premium: 353.4 / 352.5 - 1, liquidityUsd: 1_900_000, volume24hUsd: 610_000 },
    { rwaId: "tesla", name: "Tesla", assetType: "stock", mint: addr("TSLAondo"), tokenSymbol: "TSLAon", issuer: "Ondo", refPriceUsd: 352.5, refSource: "cg_index" },
    { rwaId: "tesla", name: "Tesla", assetType: "stock", mint: addr("TSLAbp"), tokenSymbol: "TSLA", issuer: "Backpack", tokenPriceUsd: 353.8, refPriceUsd: 352.5, refSource: "cg_index", premium: 353.8 / 352.5 - 1, liquidityUsd: 750_000 },
    { rwaId: "gold", name: "Gold", assetType: "commodity", mint: addr("XAUtz"), tokenSymbol: "XAUt0", issuer: "Tether", tokenPriceUsd: 3_712, refPriceUsd: 3_708, refSource: "cg_index", premium: 3_712 / 3_708 - 1, liquidityUsd: 820_000 },
  ],
};
