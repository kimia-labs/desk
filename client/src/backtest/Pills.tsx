import { ToggleGroup } from "radix-ui";
import { cn } from "@/lib/utils";

/** Rounded segmented toggle (reference: Flow / Table, Ask / Plan). One value always on. */
export function Pills<T extends string>({
  label,
  value,
  options,
  onChange,
  size = "md",
  className,
}: {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (v: T) => void;
  size?: "sm" | "md";
  className?: string;
}) {
  return (
    <ToggleGroup.Root
      type="single"
      aria-label={label}
      value={value}
      onValueChange={(v) => v && onChange(v as T)}
      className={cn("inline-flex shrink-0 items-center rounded-full bg-background/70 p-0.5 ring-1 ring-line", className)}
    >
      {options.map((o) => (
        <ToggleGroup.Item
          key={o.value}
          value={o.value}
          className={cn(
            "rounded-full font-medium text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring data-[state=on]:skeuo data-[state=on]:bg-panel-2 data-[state=on]:text-foreground",
            size === "sm" ? "h-6 px-2.5 text-[11px]" : "h-8 px-4 text-[13px]",
          )}
        >
          {o.label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
