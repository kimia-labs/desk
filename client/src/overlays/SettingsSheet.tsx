import { useState, type ReactNode } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { IconCopy } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { STATUS_DOT, VenueLogo } from "@/components/market";
import { shortKey } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { reconnectVenue } from "@/mock/feed";
import { useAccount, useDesk } from "@/store/account";
import { useMarket } from "@/store/market";
import { useSettings, type TouchIdFrequency } from "@/store/settings";
import { useUi } from "@/store/ui";
import { WalletSetup } from "@/overlays/WalletSetup";

const VENUES: Venue[] = ["pacifica", "phoenix", "jupiter_predict"];

export function SettingsSheet() {
  const open = useUi((s) => s.settingsOpen);
  return (
    <Sheet open={open} onOpenChange={(o) => useUi.getState().set({ settingsOpen: o })}>
      <SheetContent className="w-[440px] overflow-y-auto sm:max-w-[440px]">
        <SheetHeader>
          <SheetTitle>Settings</SheetTitle>
          <SheetDescription>Wallet, security, venues and appearance.</SheetDescription>
        </SheetHeader>
        <Tabs defaultValue="wallet" className="px-4 pb-6">
          <TabsList className="w-full">
            <TabsTrigger value="wallet">Wallet</TabsTrigger>
            <TabsTrigger value="security">Security</TabsTrigger>
            <TabsTrigger value="venues">Venues</TabsTrigger>
            <TabsTrigger value="appearance">Look</TabsTrigger>
            <TabsTrigger value="dev">Dev</TabsTrigger>
          </TabsList>
          <TabsContent value="wallet" className="pt-4"><WalletTab /></TabsContent>
          <TabsContent value="security" className="pt-4"><SecurityTab /></TabsContent>
          <TabsContent value="venues" className="pt-4"><VenuesTab /></TabsContent>
          <TabsContent value="appearance" className="pt-4"><AppearanceTab /></TabsContent>
          <TabsContent value="dev" className="pt-4"><DeveloperTab /></TabsContent>
        </Tabs>
      </SheetContent>
    </Sheet>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4 py-2">
      <div className="flex min-w-0 flex-col">
        <span className="text-[13px]">{label}</span>
        {hint && <span className="text-[11px] text-muted-foreground">{hint}</span>}
      </div>
      {children}
    </div>
  );
}

function WalletTab() {
  const wallet = useAccount((s) => s.wallet);
  const setWallet = useAccount((s) => s.setWallet);
  const [confirmRemove, setConfirmRemove] = useState(false);
  if (!wallet) return <WalletSetup />;

  const copy = async () => {
    await navigator.clipboard.writeText(wallet.pubkey);
    toast.success("Public key copied");
  };
  const exportKey = async () => {
    if (await authorize("Export secret key")) toast.info("Secret key export is mocked in this build");
  };
  const remove = () => {
    setWallet(null);
    toast.info("Wallet removed");
  };

  return (
    <div className="flex flex-col gap-1">
      <Row label={wallet.mode === "watch" ? "Watch-only wallet" : "Local keypair"} hint="Stored in macOS Keychain">
        <Button variant="secondary" size="sm" onClick={copy} aria-label="Copy public key">
          <span className="font-mono">{shortKey(wallet.pubkey)}</span> <IconCopy aria-hidden />
        </Button>
      </Row>
      {wallet.mode === "keypair" && (
        <Row label="Export secret key" hint="Requires Touch ID">
          <Button variant="secondary" size="sm" onClick={exportKey}>Export</Button>
        </Row>
      )}
      <Row label="Remove wallet">
        <Button variant="destructive" size="sm" onClick={() => setConfirmRemove(true)}>Remove</Button>
      </Row>
      <ConfirmDialog
        open={confirmRemove}
        onOpenChange={setConfirmRemove}
        title="Remove wallet?"
        description="Desk forgets this wallet. Export the secret key first if you want to keep it."
        confirmLabel="Remove wallet"
        onConfirm={remove}
      />
    </div>
  );
}

function SecurityTab() {
  const { touchId, confirmOrders, set } = useSettings();
  return (
    <div className="flex flex-col gap-1">
      <Row label="Touch ID" hint="How often trades ask for Touch ID">
        <Select value={touchId} onValueChange={(v) => set({ touchId: v as TouchIdFrequency })}>
          <SelectTrigger className="w-40" aria-label="Touch ID frequency"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="every">Every trade</SelectItem>
            <SelectItem value="5">Unlock for 5 min</SelectItem>
            <SelectItem value="15">Unlock for 15 min</SelectItem>
            <SelectItem value="60">Unlock for 60 min</SelectItem>
          </SelectContent>
        </Select>
      </Row>
      <Row label="Confirm orders" hint="Show a review sheet before signing">
        <Switch checked={confirmOrders} onCheckedChange={(v) => set({ confirmOrders: v })} aria-label="Confirm orders" />
      </Row>
    </div>
  );
}

function VenuesTab() {
  const desk = useDesk();
  const geoBlocked = useSettings((s) => s.geoBlocked);
  const approve = async (what: string) => {
    if (await authorize(what)) toast.success(`${what}: done (mock)`);
  };
  return (
    <div className="flex flex-col gap-1">
      {desk.venues.map((v) => (
        <Row key={v.venue} label={VENUE_LABEL[v.venue]} hint={v.status === "ok" ? "Connected" : v.status === "stale" ? "Stale" : "Not connected"}>
          <span className="flex items-center gap-2">
            <span className={cn("h-2 w-2 rounded-full", STATUS_DOT[v.status])} aria-hidden />
            <VenueLogo venue={v.venue} size={18} />
          </span>
        </Row>
      ))}
      <Row label="Pacifica agent key" hint="Lets Desk sign Pacifica orders">
        <Button variant="secondary" size="sm" onClick={() => approve("Approve Pacifica agent key")}>Approve</Button>
      </Row>
      <Row label="Phoenix" hint="Sign in with your wallet">
        <Button variant="secondary" size="sm" onClick={() => approve("Sign in to Phoenix")}>Log in</Button>
      </Row>
      <Row label="Jupiter Predict region" hint="Buys are blocked from the US, South Korea and Australia">
        <Switch
          checked={geoBlocked}
          onCheckedChange={(v) => useSettings.getState().set({ geoBlocked: v })}
          aria-label="Simulate blocked region"
        />
      </Row>
    </div>
  );
}

function AppearanceTab() {
  const { compact, set } = useSettings();
  return (
    <Row label="Compact density" hint="Tighter rows on the board">
      <Switch checked={compact} onCheckedChange={(v) => set({ compact: v })} aria-label="Compact density" />
    </Row>
  );
}

function DeveloperTab() {
  const feeds = useMarket((s) => s.feeds);
  const setFeed = useMarket((s) => s.setFeed);
  const wallet = useAccount((s) => s.wallet);
  return (
    <div className="flex flex-col gap-1">
      <p className="pb-2 text-[11px] text-muted-foreground">Simulate feed states to check every widget state.</p>
      {VENUES.map((venue) => (
        <Row key={venue} label={VENUE_LABEL[venue]} hint={feeds[venue].frozen ? "Frozen (goes stale after 10s)" : feeds[venue].status}>
          <div className="flex gap-1">
            <Button variant="secondary" size="xs" onClick={() => setFeed(venue, { frozen: !feeds[venue].frozen })}>
              {feeds[venue].frozen ? "Unfreeze" : "Freeze"}
            </Button>
            <Button variant="secondary" size="xs" onClick={() => setFeed(venue, { status: "error" })}>Break</Button>
            <Button variant="secondary" size="xs" onClick={() => reconnectVenue(venue)}>Reconnect</Button>
          </div>
        </Row>
      ))}
      <Row label="Wallet" hint={wallet ? "Connected" : "None (account widgets ask to connect)"}>
        <Button variant="secondary" size="xs" disabled={!wallet} onClick={() => useAccount.getState().setWallet(null)}>
          Disconnect
        </Button>
      </Row>
      <Row label="Onboarding">
        <Button variant="secondary" size="xs" onClick={() => useSettings.getState().set({ onboarded: false })}>
          Show again
        </Button>
      </Row>
    </div>
  );
}
