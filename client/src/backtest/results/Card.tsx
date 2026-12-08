import { useEffect, useRef, useState, type ReactNode } from "react";

/** Reference card on the desk's widget surface: title left, faint caption right ("Width = people"). */
export function Card({ title, caption, children }: { title: ReactNode; caption?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3 rounded-panel bg-panel p-4 ring-1 ring-line">
      <header className="flex items-baseline gap-3">
        <h3 className="min-w-0 flex-1 truncate text-[14px] font-medium">{title}</h3>
        {caption && <span className="shrink-0 text-[12px] text-faint">{caption}</span>}
      </header>
      {children}
    </section>
  );
}

/** Element width in px (0 until measured), for pixel-space SVG. */
export function useWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setWidth(Math.round(e.contentRect.width)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, width] as const;
}
