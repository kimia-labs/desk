import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { createWidget } from "@/board/defaultBoard";
import { useBoards, type WidgetType } from "@/store/boards";
import { useUi } from "@/store/ui";
import { CATALOG, REGISTRY } from "@/widgets/registry";
import type { WidgetGroup } from "@/widgets/types";

const GROUPS: WidgetGroup[] = ["Market data", "Prediction", "Account", "Trading", "News"];

export function addWidgetToBoard(type: WidgetType) {
  const module = REGISTRY[type];
  if (!module) return;
  useBoards.getState().addWidget(createWidget(type), module.defaultSize);
}

export function WidgetPalette() {
  const open = useUi((s) => s.widgetPaletteOpen);
  const close = () => useUi.getState().set({ widgetPaletteOpen: false });

  return (
    <Dialog open={open} onOpenChange={(o) => !o && close()}>
      <DialogContent className="max-h-[80vh] overflow-y-auto sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>Add widget</DialogTitle>
          <DialogDescription>18 widget types. Unbuilt ones are coming soon.</DialogDescription>
        </DialogHeader>
        {GROUPS.map((group) => (
          <section key={group} className="flex flex-col gap-2">
            <h3 className="text-[12px] text-muted-foreground">{group}</h3>
            <div className="grid grid-cols-3 gap-2">
              {CATALOG.filter((w) => w.group === group).map((w) => {
                const built = !!REGISTRY[w.type];
                return (
                  <button
                    key={w.type}
                    type="button"
                    disabled={!built}
                    onClick={() => {
                      addWidgetToBoard(w.type);
                      close();
                    }}
                    className="flex flex-col items-start gap-1 rounded-chip bg-panel p-3 text-left transition-colors duration-150 hover:bg-panel-2 disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-panel"
                  >
                    <span className="text-[13px] font-medium">{w.title}</span>
                    <span className="text-[11px] text-muted-foreground">{built ? w.blurb : "Coming soon"}</span>
                  </button>
                );
              })}
            </div>
          </section>
        ))}
      </DialogContent>
    </Dialog>
  );
}
