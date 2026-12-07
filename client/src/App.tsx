import { MotionConfig } from "motion/react";
import { DeskSidebar } from "@/shell/Sidebar";
import { TopNav } from "@/shell/TopNav";
import { TabStrip } from "@/shell/TabStrip";

export default function App() {
  return (
    <MotionConfig reducedMotion="user">
      <div className="flex h-full flex-col bg-background">
        <h1 className="sr-only">Desk</h1>
        <div data-tauri-drag-region className="h-10 shrink-0" />
        <div className="min-h-0 flex-1 px-2 pb-2">
          <div className="flex h-full overflow-hidden rounded-window bg-surface">
            <DeskSidebar />
            <div className="flex min-w-0 flex-1 flex-col gap-3 py-4 pr-4">
              <TopNav />
              <TabStrip />
              <section className="flex min-h-0 flex-1 items-center justify-center rounded-panel bg-panel">
                <span className="text-[13px] text-muted-foreground">Add your first widget</span>
              </section>
            </div>
          </div>
        </div>
      </div>
    </MotionConfig>
  );
}
