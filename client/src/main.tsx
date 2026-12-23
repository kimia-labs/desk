import React, { lazy, Suspense } from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { WIDGET_ID } from "./lib/windows";
import "./index.css";

// `?window=backtest`: the Backtest window (lazy, so the main window never loads its editor).
const BacktestApp = lazy(() => import("./backtest/BacktestApp"));
// `?widget=<id>`: one widget in its own window.
const PopoutApp = lazy(() => import("./PopoutApp"));
const isBacktest = new URLSearchParams(location.search).get("window") === "backtest";

/** Plain elements only: whatever broke must not be needed here. */
function Crashed() {
  return (
    <div role="alert" className="flex h-full flex-col items-center justify-center gap-3 text-[12px]">
      <p>Desk hit an error. Your open orders and positions are still on the venue.</p>
      <button type="button" className="rounded-lg bg-foreground px-3 py-1.5 font-medium text-background hover:opacity-90" onClick={() => location.reload()}>
        Reload Desk
      </button>
    </div>
  );
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary fallback={() => <Crashed />}>
      {isBacktest ? (
        <Suspense>
          <BacktestApp />
        </Suspense>
      ) : WIDGET_ID ? (
        <Suspense>
          <PopoutApp id={WIDGET_ID} />
        </Suspense>
      ) : (
        <App />
      )}
    </ErrorBoundary>
  </React.StrictMode>,
);
