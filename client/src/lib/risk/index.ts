import type { Exposure } from "./exposure";
import type { VarReport } from "./var";

export * from "./exposure";
export * from "./stress";
export * from "./var";

export type VarFn = (exposures: Exposure[]) => Promise<VarReport>;
