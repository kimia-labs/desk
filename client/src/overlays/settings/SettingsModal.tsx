import { useState } from "react";
import { IconSearch } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { useUi } from "@/store/ui";
import { FOCUS_RING } from "@/shell/navClasses";
import { SettingsQuery } from "@/overlays/settings/SettingRow";
import { SETTINGS_GROUPS, SETTINGS_SECTIONS } from "@/overlays/settings/sections";
import { keepOpenWhileRecording } from "@/overlays/settings/sections/HotkeyRows";

const close = () => useUi.getState().set({ settingsOpen: false });

/**
 * Centered settings: sections on the left (searchable), rows on the right.
 * Every control applies live (zustand), so Save and Close both just close.
 */
export function SettingsModal() {
  const open = useUi((s) => s.settingsOpen);
  const [query, setQuery] = useState("");
  const onOpenChange = (isOpen: boolean) => {
    if (isOpen) return;
    setQuery("");
    close();
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        className="flex h-[640px] max-h-[90vh] w-[900px] flex-col gap-0 overflow-hidden p-0 sm:max-w-[min(900px,calc(100%-2rem))]"
        onEscapeKeyDown={keepOpenWhileRecording}
      >
        <DialogDescription className="sr-only">Wallet, trading, venues, layouts, appearance and widget defaults.</DialogDescription>
        <div className="flex min-h-0 flex-1">
          <SectionNav query={query} onQuery={setQuery} />
          <SettingsQuery.Provider value={query.trim().toLowerCase()}>
            <SectionBody isSearching={query.trim() !== ""} />
          </SettingsQuery.Provider>
        </div>
        <DialogFooter className="m-0 flex-row items-center border-t border-line px-4 py-3">
          <span className="mr-auto text-[11px] text-muted-foreground">Changes apply right away.</span>
          <Button variant="ghost" size="sm" onClick={() => onOpenChange(false)}>Close</Button>
          <Button size="sm" onClick={() => onOpenChange(false)}>Save</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function SectionNav({ query, onQuery }: { query: string; onQuery: (q: string) => void }) {
  const active = useUi((s) => s.settingsSection);
  const isSearching = query.trim() !== "";
  return (
    <nav aria-label="Settings sections" className="flex w-56 shrink-0 flex-col gap-3 overflow-y-auto border-r border-line bg-background/40 p-3">
      <DialogTitle className="px-2 pt-1 text-[15px]">Settings</DialogTitle>
      <div className="relative">
        <IconSearch className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
        <Input value={query} onChange={(e) => onQuery(e.target.value)} placeholder="Search settings" aria-label="Search settings" className="h-8 pl-8 text-[12px]" />
      </div>
      {SETTINGS_GROUPS.map((group) => (
        <div key={group} className="flex flex-col gap-0.5">
          <p className="px-2 pb-1 text-[10px] font-semibold tracking-wider text-muted-foreground uppercase">{group}</p>
          {SETTINGS_SECTIONS.filter((s) => s.group === group).map((s) => {
            const isActive = !isSearching && s.id === active;
            return (
              <button
                key={s.id}
                type="button"
                aria-current={isActive ? "page" : undefined}
                onClick={() => {
                  onQuery("");
                  useUi.getState().set({ settingsSection: s.id });
                }}
                className={cn(
                  "flex h-8 items-center gap-2.5 rounded-md px-2 text-left text-[12px] transition-colors duration-150",
                  isActive ? "skeuo bg-panel text-foreground" : "text-muted-foreground hover:bg-panel/60 hover:text-foreground",
                  FOCUS_RING,
                )}
              >
                <s.icon className="h-4 w-4" aria-hidden />
                {s.label}
              </button>
            );
          })}
        </div>
      ))}
    </nav>
  );
}

/** One section, or while searching every section's matching rows (sections with none hide via :has). */
function SectionBody({ isSearching }: { isSearching: boolean }) {
  const active = useUi((s) => s.settingsSection);
  const sections = isSearching ? SETTINGS_SECTIONS : SETTINGS_SECTIONS.filter((s) => s.id === active);
  return (
    <div className="group/body flex min-w-0 flex-1 flex-col gap-6 overflow-y-auto px-6 py-5">
      {sections.map(({ id, label, Content }) => (
        <section key={id} aria-label={label} className={cn("flex flex-col", isSearching && "[&:not(:has([data-setting-row]))]:hidden")}>
          <h3 className="pb-1 text-[13px] font-semibold">{label}</h3>
          <Content />
        </section>
      ))}
      {isSearching && (
        <p className="py-10 text-center text-[12px] text-muted-foreground group-has-[[data-setting-row]]/body:hidden">No settings match.</p>
      )}
    </div>
  );
}
