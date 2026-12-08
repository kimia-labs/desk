import { ChangeText } from "@/components/market";
import { cn } from "@/lib/utils";

/** Signed change plus a decorative ▲/▼, so direction never relies on colour alone. */
export function ChangeWithArrow({ value, className }: { value: number; className?: string }) {
  const down = value < 0;
  return (
    <span className={cn("inline-flex items-baseline justify-end gap-1", className)}>
      <span aria-hidden className={cn("text-[0.75em]", down ? "text-neg" : "text-pos")}>
        {down ? "▼" : "▲"}
      </span>
      <ChangeText value={value} />
    </span>
  );
}
