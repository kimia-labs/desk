import { Sidebar, SidebarBody, SidebarLink } from "@/components/ui/sidebar";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { VENUE_LOGO } from "@/components/market";
import { VENUE_LABEL, type VenueAccount } from "@/model";
import { useDesk } from "@/store/account";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { addWidgetToBoard } from "@/overlays/WidgetPalette";
import { VenueSummary } from "@/shell/VenueSummary";

const TILE = "h-12 gap-3 rounded-2xl p-0 hover:bg-panel";

/** App chrome, independent of boards (Layout.md). Venue tiles only; logo, wallet, settings live in TopNav. */
export function DeskSidebar() {
  const open = useSettings((s) => s.sidebarOpen);
  const hiddenVenues = useSettings((s) => s.hiddenVenues);
  const setOpen = (next: boolean | ((o: boolean) => boolean)) =>
    useSettings.getState().set({ sidebarOpen: typeof next === "function" ? next(open) : next });
  const desk = useDesk();

  return (
    <Sidebar open={open} setOpen={setOpen}>
      {/* no right padding: the board column's pl-4 is the gap, so a hidden sidebar leaves none */}
      <SidebarBody className="gap-3 bg-transparent pr-0 pl-3 dark:bg-transparent">
        <div className="flex flex-1 flex-col gap-2 overflow-x-hidden overflow-y-auto">
          {desk.venues
            .filter((v) => !hiddenVenues.includes(v.venue))
            .map((account) => (
              <VenueTile key={account.venue} account={account} />
            ))}
        </div>
      </SidebarBody>
    </Sidebar>
  );
}

function VenueTile({ account }: { account: VenueAccount }) {
  const name = VENUE_LABEL[account.venue];
  const openPositions = () => {
    const board = useBoards.getState().boards.find((b) => b.id === useBoards.getState().activeBoardId);
    if (!board?.widgets.some((w) => w.type === "positions")) addWidgetToBoard("positions");
  };

  return (
    <Popover>
      <PopoverTrigger asChild>
        <SidebarLink
          className={TILE}
          aria-label={`${name} account`}
          link={{
            label: name,
            href: "#",
            icon: (
              <span className="flex h-12 w-12 shrink-0 items-center justify-center">
                <img src={VENUE_LOGO[account.venue]} alt="" width={26} height={26} className="h-[26px] w-[26px] rounded-md" />
              </span>
            ),
          }}
        />
      </PopoverTrigger>
      <PopoverContent side="right" align="start" className="flex w-64 flex-col gap-2">
        <VenueSummary account={account} />
        <Button variant="secondary" size="sm" onClick={openPositions}>
          Open positions widget
        </Button>
      </PopoverContent>
    </Popover>
  );
}
