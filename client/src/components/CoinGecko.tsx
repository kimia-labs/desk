import coingeckoLogo from "@/assets/coingecko.svg";
import { openExternal } from "@/lib/persist";
import { cn } from "@/lib/utils";

/** Always beside the name, so it stays silent for screen readers. */
export function CoinGeckoLogo({ size = 12, className }: { size?: number; className?: string }) {
  return <img src={coingeckoLogo} alt="" width={size} height={size} className={cn("inline-block shrink-0", className)} />;
}

/** The credit CoinGecko's terms ask for wherever its data shows. */
export function CoinGeckoCredit() {
  return (
    <button type="button" onClick={() => void openExternal("https://www.coingecko.com/en/api")} className="inline-flex items-center gap-1 text-[10px] text-faint hover:text-foreground">
      <CoinGeckoLogo />
      Data by CoinGecko
    </button>
  );
}

/** Under every screen that looks up the user's own wallet there. */
export function OwnAddressNote({ className }: { className?: string }) {
  return <p className={cn("text-[11px] text-muted-foreground", className)}>Your wallet address goes to CoinGecko through your desk server.</p>;
}
