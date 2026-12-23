import { useEffect } from "react";
import { IconArrowLeft } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { NeedsWallet, WidgetLoading } from "@/board/WidgetStates";
import { hasWallet, useAccount, useDesk } from "@/store/account";
import { ActivitySections } from "@/pages/portfolio/ActivitySections";
import { EquityChart } from "@/pages/portfolio/EquityChart";
import { EquitySummary } from "@/pages/portfolio/EquitySummary";
import { VenueCards } from "@/pages/portfolio/VenueCards";
import { ExecutionSection } from "@/pages/portfolio/execution";
import { HistorySection } from "@/pages/portfolio/history";
import { OrderLogSection } from "@/pages/portfolio/orderLog";
import { JournalSection } from "@/pages/portfolio/journal";
import { RiskSection } from "@/pages/portfolio/risk";
import { TransfersSection } from "@/pages/portfolio/transfers";
import { WalletsSection } from "@/pages/portfolio/wallets";
import { LpSection } from "@/pages/portfolio/wallets/lp";
import { useWalletEntries } from "@/store/journal";

const OPEN_DIALOG = '[role="dialog"], [role="alertdialog"]';

/** Full-page portfolio across venues (ui-brief-3 §5). */
export function PortfolioPage({ onBack }: { onBack: () => void }) {
  useEscapeToLeave(onBack);
  return (
    <div className="h-full overflow-auto">
      <div className="mx-auto flex max-w-[1600px] flex-col gap-3 p-4">
        <PageHeader onBack={onBack} />
        <PortfolioBody />
      </div>
    </div>
  );
}

/** Escape goes back unless it is closing a dialog or popover opened from the page. */
function useEscapeToLeave(onBack: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || document.querySelector(OPEN_DIALOG)) return;
      onBack();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack]);
}

function PageHeader({ onBack }: { onBack: () => void }) {
  return (
    <header className="flex items-center gap-3">
      <Button size="sm" variant="ghost" onClick={onBack} aria-label="Back to board (Esc)">
        <IconArrowLeft aria-hidden />
        Back
      </Button>
      <h1 className="text-[18px] font-semibold">Portfolio</h1>
    </header>
  );
}

function PortfolioBody() {
  const wallet = useAccount((s) => s.wallet);
  const walletLoaded = useAccount((s) => s.walletLoaded);
  const deskLoaded = useAccount((s) => s.desk !== null);
  const desk = useDesk();
  const entries = useWalletEntries();

  if (!walletLoaded) return <WidgetLoading />;
  if (!hasWallet(wallet))
    return (
      <div className="h-80 rounded-panel bg-panel">
        <NeedsWallet action="see your portfolio" />
      </div>
    );

  return (
    <>
      <div className="grid grid-cols-1 gap-3 lg:grid-cols-[minmax(240px,1fr)_3fr]">
        <div className="rounded-panel bg-panel p-4">{deskLoaded ? <EquitySummary desk={desk} /> : <WidgetLoading rows={3} />}</div>
        <EquityChart />
      </div>
      <VenueCards venues={desk.venues} />
      <WalletsSection />
      <LpSection />
      <RiskSection />
      <ActivitySections />
      <ExecutionSection entries={entries} />
      <JournalSection />
      <HistorySection />
      <TransfersSection />
      <OrderLogSection />
    </>
  );
}
