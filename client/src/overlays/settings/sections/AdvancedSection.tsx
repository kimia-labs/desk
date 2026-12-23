import { useState } from "react";
import { toast } from "sonner";
import { IconBuildingBank, IconBug, IconDatabase, IconLogout, IconServer } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import {
  DEFAULT_SERVER_URL,
  DEV_ORDER_STATES,
  isDesktopSource,
  source,
  type DataSourceKind,
  type DevCgState,
  type DevOrderState,
  type DevVenueState,
} from "@/data/source";
import { VENUE_LABEL } from "@/model";
import { useAccount } from "@/store/account";
import { VENUES, useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { RpcRow } from "@/overlays/settings/sections/RpcRow";
import { disconnectWallet } from "@/overlays/settings/walletActions";

type DeskVenue = (typeof VENUES)[number];

const RELOAD_DELAY_MS = 300;

const ORDER_STATE_LABEL: Record<DevOrderState, string> = {
  none: "None",
  unknown: "Unknown (no confirm)",
  pending: "Pending",
  partially_filled: "Partially filled",
  rejected: "Rejected",
  every_other_rejected: "Every other rejected",
  geo_blocked: "Geo-blocked",
  not_onboarded: "Not onboarded",
  rate_limited: "Rate limited",
  signer: "Touch ID cancelled",
};

const CG_STATE_LABEL: Record<DevCgState, string> = { data: "Data", empty: "Empty", loading: "Loading", off: "Off (no key)" };

const SOURCE_LABEL: Record<DataSourceKind, string> = { server: "Server", rust: "Direct", mock: "Mock" };
const SOURCE_KINDS = Object.keys(SOURCE_LABEL) as DataSourceKind[];
/** Mock is a dev tool: offered in vite dev and plain browsers, not in a release desktop build. */
const OFFERS_MOCK = import.meta.env.DEV || !("__TAURI_INTERNALS__" in window);
/** What the desktop app's content policy accepts (client/src-tauri/src/csp.rs). */
const SERVER_URL_RE = /^(https:\/\/[a-z0-9.-]+|http:\/\/(localhost|127\.0\.0\.1))(:\d+)?\/?$/i;

// stores hold the old source's data; a fresh start is the honest switch
const restartDataLayer = () => setTimeout(() => location.reload(), RELOAD_DELAY_MS);

const isDataSourceKind = (v: string): v is DataSourceKind => v in SOURCE_LABEL;

const switchSource = (v: string) => {
  if (!isDataSourceKind(v)) return;
  useSettings.getState().set({ dataSource: v });
  restartDataLayer();
};

export function AdvancedSection() {
  const dataSource = useSettings((s) => s.dataSource);
  const hasWallet = useAccount((s) => s.wallet.kind !== "none");
  return (
    <>
      <SettingRow icon={IconDatabase} title="Data source" description="Server: the Desk server. Direct: the desktop app talks to venues itself. Mock: fake data.">
        <Select value={dataSource} onValueChange={switchSource}>
          <SelectTrigger className="w-28" aria-label="Data source"><SelectValue /></SelectTrigger>
          <SelectContent>
            {SOURCE_KINDS.filter((k) => k !== "mock" || OFFERS_MOCK || dataSource === "mock").map((k) => (
              <SelectItem key={k} value={k}>{SOURCE_LABEL[k]}</SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <ServerUrlRow />
      <RpcRow />
      {source?.dev && <DevControls dev={source.dev} />}
      <SettingRow icon={IconLogout} title="Wallet" description={hasWallet ? "Connected" : "None (account widgets ask to connect)"}>
        <Button variant="secondary" size="xs" disabled={!hasWallet} onClick={() => void disconnectWallet()}>Disconnect</Button>
      </SettingRow>
    </>
  );
}

/** Typed freely; on blur/Enter a valid address (or empty = default) is saved, for the next start of the desktop app. */
function ServerUrlRow() {
  const serverUrl = useSettings((s) => s.serverUrl);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    const url = draft?.trim();
    setDraft(null);
    if (url === undefined || url === serverUrl) return;
    if (url && !SERVER_URL_RE.test(url)) return void toast.error("Use an https:// address like https://desk.example.com. http:// works only for localhost.");
    useSettings.getState().set({ serverUrl: url });
    // the desktop app lets the page reach one server, chosen at launch
    if (isDesktopSource(source)) return void toast("Saved. Quit and reopen Desk to use this server.", { duration: Infinity });
    restartDataLayer();
  };
  return (
    <SettingRow icon={IconServer} title="Server URL" description={`Used when the data source is Server. Empty = ${DEFAULT_SERVER_URL}`}>
      <Input
        aria-label="Server URL"
        spellCheck={false}
        value={draft ?? serverUrl}
        placeholder={DEFAULT_SERVER_URL}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
        className="w-56 font-mono text-[12px]"
      />
    </SettingRow>
  );
}

function DevControls({ dev }: { dev: NonNullable<typeof source.dev> }) {
  const feeds = useMarket((s) => s.feeds);
  const [forcedOrder, setForcedOrder] = useState<DevOrderState>(() => dev.forcedOrder());
  const [forced, setForced] = useState<Partial<Record<DeskVenue, DevVenueState>>>({});
  const force = (venue: DeskVenue, state: DevVenueState) => {
    dev.setVenue(venue, state);
    setForced((f) => ({ ...f, [venue]: state }));
  };
  const forceOrder = (v: string) => {
    dev.forceOrder(v as DevOrderState);
    setForcedOrder(v as DevOrderState);
  };
  const [cgState, setCgState] = useState<DevCgState>("data");
  const forceCg = (v: string) => {
    dev.setCg(v as DevCgState);
    setCgState(v as DevCgState);
  };
  return (
    <>
      <SettingRow icon={IconBug} title="Force order result" description="Every order ends in this state until set back to None">
        <Select value={forcedOrder} onValueChange={forceOrder}>
          <SelectTrigger className="w-40" aria-label="Force order result"><SelectValue /></SelectTrigger>
          <SelectContent>
            {DEV_ORDER_STATES.map((s) => (
              <SelectItem key={s} value={s}>{ORDER_STATE_LABEL[s]}</SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <SettingRow icon={IconBug} title="CoinGecko" description="Every CoinGecko widget answers with this">
        <Select value={cgState} onValueChange={forceCg}>
          <SelectTrigger className="w-40" aria-label="CoinGecko state"><SelectValue /></SelectTrigger>
          <SelectContent>
            {(Object.keys(CG_STATE_LABEL) as DevCgState[]).map((s) => (
              <SelectItem key={s} value={s}>{CG_STATE_LABEL[s]}</SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {VENUES.map((venue) => (
        <SettingRow
          key={venue}
          icon={IconBuildingBank}
          title={`${VENUE_LABEL[venue]} feed`}
          description={forced[venue] === "frozen" ? "Frozen (goes stale after 10s)" : `Simulate feed states · ${feeds[venue].status}`}
        >
          <div className="flex gap-1">
            <Button variant="secondary" size="xs" onClick={() => force(venue, "frozen")}>Freeze</Button>
            <Button variant="secondary" size="xs" onClick={() => force(venue, "error")}>Break</Button>
            <Button variant="secondary" size="xs" onClick={() => force(venue, "live")}>Reconnect</Button>
          </div>
        </SettingRow>
      ))}
    </>
  );
}
