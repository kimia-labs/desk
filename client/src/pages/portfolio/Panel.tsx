import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export function Panel({ id, title, aside, className, children }: { id?: string; title: string; aside?: ReactNode; className?: string; children: ReactNode }) {
  return (
    <section id={id} aria-label={title} className={cn("flex min-w-0 flex-col rounded-panel bg-panel", className)}>
      <header className="flex h-10 shrink-0 items-center gap-2 border-b border-line px-4">
        <h2 className="text-[13px] font-medium">{title}</h2>
        {aside && <div className="ml-auto flex items-center gap-1">{aside}</div>}
      </header>
      {children}
    </section>
  );
}
