import { createContext, useContext, type ReactNode } from "react";
import type { Icon } from "@tabler/icons-react";
import { cn } from "@/lib/utils";

/** Lower-cased search text; "" = no search. Rows that don't match hide themselves. */
export const SettingsQuery = createContext("");

type Props = {
  icon: Icon;
  title: string;
  description?: ReactNode;
  /** control under the text instead of beside it (wide forms) */
  isStacked?: boolean;
  children?: ReactNode;
};

/** One setting: icon + title + description + control. */
export function SettingRow({ icon: RowIcon, title, description, isStacked = false, children }: Props) {
  const query = useContext(SettingsQuery);
  const searchable = `${title} ${typeof description === "string" ? description : ""}`.toLowerCase();
  if (query && !searchable.includes(query)) return null;

  return (
    <div data-setting-row className={cn("flex gap-3 border-b border-line py-3 last:border-b-0", isStacked ? "flex-col" : "items-center")}>
      <div className="flex min-w-0 flex-1 items-start gap-3">
        <span className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-md bg-panel-2/60 text-muted-foreground">
          <RowIcon className="h-4 w-4" aria-hidden />
        </span>
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-[13px] font-medium">{title}</span>
          {description && <span className="text-[11px] text-muted-foreground">{description}</span>}
        </div>
      </div>
      {children && <div className={cn("shrink-0", isStacked && "pl-10")}>{children}</div>}
    </div>
  );
}
