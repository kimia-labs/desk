import { useEffect, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { IconSettings, IconWallet } from "@tabler/icons-react";
import { Sidebar, SidebarBody, SidebarLink, useSidebar } from "@/components/ui/sidebar";
import kimiaMark from "@/assets/brand/kimia-mark.png";
import pacificaLogo from "@/assets/venues/pacifica.png";
import phoenixLogo from "@/assets/venues/phoenix.png";
import jupiterLogo from "@/assets/venues/jupiter.svg";

const VENUES = [
  { name: "Pacifica", logo: pacificaLogo },
  { name: "Phoenix", logo: phoenixLogo },
  { name: "Jupiter Predict", logo: jupiterLogo },
];

const ICON = "h-6 w-6 shrink-0 text-neutral-400";
const TILE = "h-12 gap-3 rounded-2xl p-0 hover:bg-panel";

export function DeskSidebar() {
  const [open, setOpen] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey && e.key === "\\") setOpen((o) => !o);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <Sidebar open={open} setOpen={setOpen}>
      <SidebarBody className="gap-3 bg-transparent px-3 dark:bg-transparent">
        <SidebarContent />
      </SidebarBody>
    </Sidebar>
  );
}

function SidebarContent() {
  const { open, setOpen } = useSidebar();

  return (
    <>
      <Logo open={open} onToggle={() => setOpen(!open)} />

      <div className="flex flex-1 flex-col gap-2 overflow-x-hidden overflow-y-auto">
        {VENUES.map((venue) => (
          <SidebarLink
            key={venue.name}
            className={TILE}
            link={{
              label: venue.name,
              href: "#",
              icon: (
                <TileIcon>
                  <img src={venue.logo} alt="" width={26} height={26} className="h-[26px] w-[26px] rounded-md" />
                </TileIcon>
              ),
            }}
          />
        ))}

        <div className="my-2 h-px shrink-0 bg-line" />

        <SidebarLink
          className={TILE}
          link={{ label: "Wallet", href: "#", icon: <TileIcon><IconWallet className={ICON} aria-hidden /></TileIcon> }}
        />
        <SidebarLink
          className={TILE}
          link={{ label: "Settings", href: "#", icon: <TileIcon><IconSettings className={ICON} aria-hidden /></TileIcon> }}
        />
      </div>
    </>
  );
}

function Logo({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  return (
    <button
      type="button"
      onClick={onToggle}
      aria-label={open ? "Collapse sidebar (⌘\\)" : "Expand sidebar (⌘\\)"}
      aria-expanded={open}
      className="flex h-14 shrink-0 items-center gap-3 rounded-full text-left"
    >
      <span className="flex h-12 w-12 shrink-0 items-center justify-center rounded-full bg-neutral-950 transition-colors duration-150 hover:bg-black">
        <img src={kimiaMark} alt="" width={24} height={24} className="h-6 w-6" />
      </span>
      {open && (
        <motion.span
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          className="text-[17px] font-semibold whitespace-pre"
        >
          Desk
        </motion.span>
      )}
    </button>
  );
}

function TileIcon({ children }: { children: ReactNode }) {
  return <span className="flex h-12 w-12 shrink-0 items-center justify-center">{children}</span>;
}
