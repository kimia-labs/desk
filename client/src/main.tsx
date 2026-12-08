import React, { lazy, Suspense } from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./index.css";

// `?window=backtest`: the Backtest window (lazy, so the main window never loads its editor).
const BacktestApp = lazy(() => import("./backtest/BacktestApp"));
const isBacktest = new URLSearchParams(location.search).get("window") === "backtest";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {isBacktest ? (
      <Suspense>
        <BacktestApp />
      </Suspense>
    ) : (
      <App />
    )}
  </React.StrictMode>,
);
