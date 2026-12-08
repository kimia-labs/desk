"use client";

import { useEffect, useState } from "react";
import s from "./DownloadButton.module.css";

const SHOW_MS = 2200;

/** "Download for Mac" until the app ships: a click rolls the label to "Coming soon", then back. */
export function DownloadButton({ className = "", plain = false }: { className?: string; plain?: boolean }) {
  const [soon, setSoon] = useState(false);

  useEffect(() => {
    if (!soon) return;
    const t = setTimeout(() => setSoon(false), SHOW_MS);
    return () => clearTimeout(t);
  }, [soon]);

  return (
    <button
      type="button"
      className={`${s.button} ${plain ? s.plain : ""} ${className}`}
      data-soon={soon || undefined}
      onClick={() => setSoon(true)}
    >
      {/* both labels share one grid cell, so the button keeps the wider label's width */}
      <span className={`${s.label} ${s.from}`} aria-hidden={soon}>
        Download for Mac
      </span>
      <span className={`${s.label} ${s.to}`} aria-hidden={!soon}>
        Coming soon
      </span>
      <span className={s.srOnly} aria-live="polite">
        {soon ? "Coming soon" : ""}
      </span>
    </button>
  );
}
