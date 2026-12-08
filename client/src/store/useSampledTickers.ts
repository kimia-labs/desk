import { useEffect, useState } from "react";
import { useMarket } from "./market";

/** Tickers map sampled every `intervalMs` instead of every 50ms flush: for whole-table widgets (funding, OI, screener). */
export function useSampledTickers(intervalMs = 1000) {
  const [tickers, setTickers] = useState(() => useMarket.getState().tickers);
  useEffect(() => {
    // first sample now (data may have landed since mount), then once per interval; same ref = no re-render
    const sample = () => setTickers(useMarket.getState().tickers);
    sample();
    const id = setInterval(sample, intervalMs);
    return () => clearInterval(id);
  }, [intervalMs]);
  return tickers;
}
