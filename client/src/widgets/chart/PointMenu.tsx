import type { ReactNode } from "react";
import { DropdownMenu, DropdownMenuContent, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";

/** Point inside the chart's plot wrapper (the positioned parent), in px. */
export type Point = { x: number; y: number };

/** Keyboard-navigable menu opened at a point (right-click, line click); Esc / click outside closes. */
export function PointMenu({ at, title, onClose, children }: { at: Point | null; title?: string; onClose: () => void; children: ReactNode }) {
  return (
    <DropdownMenu open={at !== null} onOpenChange={(open) => !open && onClose()}>
      <DropdownMenuTrigger asChild>
        <span tabIndex={-1} className="pointer-events-none absolute size-0" style={at ? { left: at.x, top: at.y } : undefined} />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-auto text-[12px]">
        {title && <DropdownMenuLabel className="text-[11px]">{title}</DropdownMenuLabel>}
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
