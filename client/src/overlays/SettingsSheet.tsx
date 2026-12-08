import { useEffect, useState, type KeyboardEvent, type ReactNode } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { IconCopy } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { STATUS_DOT, VenueLogo } from "@/components/market";
import { PacificaBetaCode } from "@/components/PacificaBetaCode";
import { shortKey } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { cn } from "@/lib/utils";
import {
  PACIFICA_DEPOSIT_BLOCKED,
  PHOENIX_FUNDS_NOTE,
  PHOENIX_RENT_NOTE,
  activatePhoenix,
  approvePacificaKey,
  movePhoenixFunds,
  withdrawPacifica,
  type FundsAsset,
} from "@/lib/venueSetup";
import { Input } from "@/components/ui/input";
import { VENUE_LABEL, type SecurityMode, type Venue } from "@/model";
import { DEV_ORDER_STATES, source, toErrorDto, type DevOrderState, type DevVenueState } from "@/data/source";
import { setWallet, useAccount, useDesk } from "@/store/account";
import { VENUES, useMarket } from "@/store/market";
import { useSettings, type SizePresets, type TouchIdFrequency } from "@/store/settings";
import { DEFAULT_HOTKEYS, HOTKEY_ACTIONS, HOTKEY_LABEL, bindingProblem, formatCombo, keyCombo, type HotkeyAction } from "@/lib/hotkeys";
import { useUi } from "@/store/ui";
import { LARGE_ORDER_MAX_PCT, LARGE_ORDER_MIN_PCT, MAX_SIZE_PRESETS, parseSizePresets } from "@/lib/trading";
import { WalletSetup } from "@/overlays/WalletSetup";

/** Runs a source command, toasting its ErrorDto on failure. */
async function attempt<T>(run: () => Promise<T>): Promise<T | undefined> {
  try {
    return await run();
  } catch (e) {
    toast.error(toErrorDto(e).message);
  }
}

const removeWallet = async () => {
  const status = await attempt(() => source.walletDelete());
  if (status) setWallet(status);
  return !!status;
};

export function SettingsSheet() {
  const open = useUi((s) => s.settingsOpen);
  return (
    <Sheet open={open} onOpenChange={(o) => useUi.getState().set({ settingsOpen: o })}>
      <SheetContent className="w-[440px] overflow-y-auto sm:max-w-[440px]" onEscapeKeyDown={keepSheetWhileRecording}>
        <SheetHeader>
          <SheetTitle>Settings</SheetTitle>
          <SheetDescription>Wallet, security, venues and appearance.</SheetDescription>
        </SheetHeader>
        <Tabs defaultValue="wallet" className="px-4 pb-6">
          <TabsList className="w-full">
            <TabsTrigger value="wallet">Wallet</TabsTrigger>
            <TabsTrigger value="security">Trading</TabsTrigger>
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
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [exported, setExported] = useState<string | null>(null);
  if (wallet.kind === "none") return <WalletSetup />;
  const pubkey = wallet.pubkey ?? "";

  const copy = async () => {
    await navigator.clipboard.writeText(pubkey);
    toast.success("Public key copied");
  };
  const exportKey = async () => {
    // key export always asks, whatever the unlock window
    if (!(await authorize("Export secret key", { always: true }))) return;
    const secret = await attempt(() => source.walletExport());
    if (secret) setExported(secret);
  };
  const remove = async () => {
    if (await removeWallet()) toast.info("Wallet removed");
  };

  return (
    <div className="flex flex-col gap-1">
      <Row
        label={wallet.kind === "watch_only" ? "Watch-only wallet" : "Local keypair"}
        hint={wallet.kind === "watch_only" ? "Public key only, can't sign" : "Stored in macOS Keychain"}
      >
        <Button variant="secondary" size="sm" onClick={copy} aria-label="Copy public key">
          <span className="font-mono">{shortKey(pubkey)}</span> <IconCopy aria-hidden />
        </Button>
      </Row>
      {wallet.kind === "key" && (
        <Row label="Export secret key" hint="Always asks for Touch ID">
          <Button variant="secondary" size="sm" onClick={exportKey}>Export</Button>
        </Row>
      )}
      <SecretDialog secret={exported} onClose={() => setExported(null)} />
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

/** Secret shown once after export: masked until revealed, copy on request. */
function SecretDialog({ secret, onClose }: { secret: string | null; onClose: () => void }) {
  const [shown, setShown] = useState(false);
  const close = () => {
    setShown(false);
    onClose();
  };
  const copy = async () => {
    if (!secret) return;
    await navigator.clipboard.writeText(secret);
    toast.success("Secret key copied. Clear your clipboard after saving it.");
  };
  return (
    <Dialog open={secret !== null} onOpenChange={(o) => !o && close()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Secret key</DialogTitle>
          <DialogDescription>Anyone with this key controls the wallet. Never share it or paste it into a website.</DialogDescription>
        </DialogHeader>
        <p
          aria-label={shown ? "Secret key" : "Secret key, hidden"}
          className={cn("rounded-control bg-background/60 p-3 font-mono text-[12px] break-all", !shown && "blur-sm select-none")}
        >
          {secret}
        </p>
        <DialogFooter>
          <Button variant="secondary" onClick={() => setShown((s) => !s)}>{shown ? "Hide" : "Reveal"}</Button>
          <Button variant="secondary" onClick={copy}>
            <IconCopy aria-hidden /> Copy
          </Button>
          <Button onClick={close}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

const toMode = (f: TouchIdFrequency): SecurityMode => (f === "every" ? { mode: "every_trade" } : { mode: "window", minutes: Number(f) });
const fromMode = (m: SecurityMode): TouchIdFrequency => (m.mode === "every_trade" ? "every" : (String(m.minutes) as TouchIdFrequency));

function SecurityTab() {
  const touchId = useSettings((s) => s.touchId);
  const confirmOrders = useSettings((s) => s.confirmOrders);
  const set = useSettings((s) => s.set);
  // the source persists the mode (Rust store / mock localStorage); settings keeps a cache for authorize()
  useEffect(() => {
    source.securityGet().then((m) => set({ touchId: fromMode(m) }), () => {});
  }, [set]);
  const change = async (v: string) => {
    const f = v as TouchIdFrequency;
    if ((await attempt(async () => (await source.securitySet(toMode(f)), true))) === true) set({ touchId: f });
  };
  return (
    <div className="flex flex-col gap-1">
      <Row label="Touch ID for trades" hint="Withdrawals, approvals and key export always ask">
        <Select value={touchId} onValueChange={change}>
          <SelectTrigger className="w-44" aria-label="Touch ID for trades"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="every">Every trade</SelectItem>
            <SelectItem value="5">Unlock window · 5 min</SelectItem>
            <SelectItem value="15">Unlock window · 15 min</SelectItem>
            <SelectItem value="60">Unlock window · 60 min</SelectItem>
          </SelectContent>
        </Select>
      </Row>
      <Row label="Confirm every order" hint="Review each order before signing">
        <Switch checked={confirmOrders} onCheckedChange={(v) => set({ confirmOrders: v })} aria-label="Confirm every order" />
      </Row>
      <LargeOrderField />
      <SizePresetsField />
      <HotkeysField />
    </div>
  );
}

/** Rebind: click a combo, press the new one (Esc cancels). Off while Settings is open. */
function HotkeysField() {
  const hotkeys = useSettings((s) => s.hotkeys);
  const [recording, setRecording] = useState<HotkeyAction | null>(null);
  const record = (action: HotkeyAction) => (e: KeyboardEvent<HTMLButtonElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") return setRecording(null);
    const combo = keyCombo(e.nativeEvent);
    if (!combo) return;
    const problem = bindingProblem(hotkeys, action, combo);
    if (problem) return void toast.error(problem);
    useSettings.getState().set({ hotkeys: { ...hotkeys, [action]: combo } });
    setRecording(null);
  };
  return (
    <>
      <div className="flex items-center justify-between pt-3 pb-1">
        <p className="text-[11px] font-medium text-muted-foreground">Hotkeys · act on the focused widget's market</p>
        <Button variant="ghost" size="xs" onClick={() => useSettings.getState().set({ hotkeys: DEFAULT_HOTKEYS })}>
          Reset to defaults
        </Button>
      </div>
      {HOTKEY_ACTIONS.map((action) => {
        const isRecording = recording === action;
        return (
          <Row key={action} label={HOTKEY_LABEL[action]}>
            <Button
              variant="secondary"
              size="sm"
              data-recording={isRecording || undefined}
              aria-label={isRecording ? `Press the new keys for ${HOTKEY_LABEL[action]}, Escape cancels` : `Change ${HOTKEY_LABEL[action]} hotkey`}
              onClick={() => setRecording(action)}
              onBlur={() => isRecording && setRecording(null)}
              onKeyDown={isRecording ? record(action) : undefined}
              className={cn("min-w-24 font-mono", isRecording && "text-warn")}
            >
              {isRecording ? "Press keys…" : <kbd>{formatCombo(hotkeys[action])}</kbd>}
            </Button>
          </Row>
        );
      })}
    </>
  );
}

/** Esc while recording a hotkey cancels the recording, not the sheet. */
const keepSheetWhileRecording = (e: globalThis.KeyboardEvent) => {
  if (e.target instanceof Element && e.target.closest("[data-recording]")) e.preventDefault();
};

const PRESETS_HINT = `Ticket size buttons, up to ${MAX_SIZE_PRESETS} comma-separated numbers`;

/** Comma-separated preset values; typed freely, validated on blur (invalid reverts). */
function SizePresetsField() {
  const presets = useSettings((s) => s.sizePresets);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null) return;
    const values = parseSizePresets(draft);
    if (values) useSettings.getState().set({ sizePresets: { ...presets, values } });
    else toast.error(`Size presets: ${PRESETS_HINT.toLowerCase()}, each above 0`);
    setDraft(null);
  };
  const setUnit = (unit: string) => useSettings.getState().set({ sizePresets: { ...presets, unit: unit as SizePresets["unit"] } });
  return (
    <Row label="Size presets" hint={PRESETS_HINT}>
      <span className="flex items-center gap-1.5">
        <Input
          inputMode="decimal"
          aria-label="Size presets, comma-separated"
          value={draft ?? presets.values.join(", ")}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-32 text-right font-mono tabular-nums"
        />
        <Select value={presets.unit} onValueChange={setUnit}>
          <SelectTrigger className="w-20" aria-label="Size preset unit"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="usd">USD</SelectItem>
            <SelectItem value="base">Base</SelectItem>
          </SelectContent>
        </Select>
      </span>
    </Row>
  );
}

/** % of available that triggers the review; typed freely, clamped on blur. */
function LargeOrderField() {
  const largeOrderPct = useSettings((s) => s.largeOrderPct);
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    const typed = Number(draft);
    if (draft !== null && draft.trim() !== "" && Number.isFinite(typed)) {
      useSettings.getState().set({ largeOrderPct: Math.round(Math.min(LARGE_ORDER_MAX_PCT, Math.max(LARGE_ORDER_MIN_PCT, typed))) });
    }
    setDraft(null);
  };
  return (
    <Row label="Large order warning" hint={`Review orders above this % of available. ${LARGE_ORDER_MAX_PCT} turns it off.`}>
      <span className="flex items-center gap-1.5">
        <Input
          inputMode="numeric"
          aria-label="Large order warning, percent of available balance"
          value={draft ?? String(largeOrderPct)}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => (e.key === "Enter" ? commit() : null)}
          className="w-16 text-right font-mono tabular-nums"
        />
        <span className="text-[13px] text-muted-foreground">%</span>
      </span>
    </Row>
  );
}

function VenuesTab() {
  const desk = useDesk();
  const wallet = useAccount((s) => s.wallet);
  const gates = useUi((s) => s.venueGates);
  const setVenueGate = useUi((s) => s.setVenueGate);
  const canSign = wallet.kind === "key";
  const signHint = wallet.kind === "watch_only" ? "Watch-only wallet can't sign" : "Connect a wallet first";
  const [funds, setFunds] = useState<"deposit" | "withdraw" | null>(null);
  return (
    <div className="flex flex-col gap-1">
      {desk.venues.map((v) => (
        <Row key={v.venue} label={VENUE_LABEL[v.venue]} hint={gates[v.venue] === "geo_blocked" ? GEO_HINT[v.venue] : v.status === "ok" ? "Connected" : v.status === "stale" ? "Stale" : "Not connected"}>
          <span className="flex items-center gap-2">
            {gates[v.venue] === "geo_blocked" && (
              <Button variant="secondary" size="xs" onClick={() => setVenueGate(v.venue, null)}>Retry</Button>
            )}
            <span className={cn("h-2 w-2 rounded-full", STATUS_DOT[v.status])} aria-hidden />
            <VenueLogo venue={v.venue} size={18} />
          </span>
        </Row>
      ))}
      <p className="pt-3 pb-1 text-[11px] font-medium text-muted-foreground">Setup</p>
      <Row
        label="Pacifica trading key"
        hint={wallet.pacificaAgent ? `Approved · ${shortKey(wallet.pacificaAgent)}` : "Lets Desk sign Pacifica orders without asking your main key"}
      >
        <Button variant="secondary" size="sm" disabled={!canSign} title={canSign ? undefined : signHint} onClick={approvePacificaKey}>
          {wallet.pacificaAgent ? "Re-approve" : "Approve trading key"}
        </Button>
      </Row>
      <Row
        label="Pacifica beta code"
        hint={gates.pacifica === "beta_required" ? "Pacifica says this wallet needs beta access" : "Only if Pacifica asks for one"}
      >
        <PacificaBetaCode disabled={!canSign} />
      </Row>
      <Row label="Pacifica deposit" hint={PACIFICA_DEPOSIT_BLOCKED}>
        <Button variant="secondary" size="sm" disabled title={PACIFICA_DEPOSIT_BLOCKED}>
          Deposit
        </Button>
      </Row>
      <Row label="Pacifica withdraw" hint="USDC to your main wallet. $1 fee, Touch ID every time.">
        <WithdrawForm disabled={!canSign} />
      </Row>
      <Row label="Phoenix account" hint={PHOENIX_RENT_NOTE}>
        <Button variant="secondary" size="sm" disabled={!canSign} title={canSign ? undefined : signHint} onClick={activatePhoenix}>
          Activate
        </Button>
      </Row>
      <Row label="Phoenix funds" hint="USDC or SOL collateral for Phoenix perps">
        <span className="flex gap-2">
          {(["deposit", "withdraw"] as const).map((d) => (
            <Button key={d} variant="secondary" size="sm" disabled={!canSign} title={canSign ? undefined : signHint} onClick={() => setFunds(d)}>
              {d === "deposit" ? "Deposit" : "Withdraw"}
            </Button>
          ))}
        </span>
      </Row>
      <FundsDialog direction={funds} onClose={() => setFunds(null)} />
      <Row label="Jupiter Predict region" hint="Buying is blocked in some regions (e.g. US, South Korea, Australia). Selling and claiming still work." >
        <span />
      </Row>
    </div>
  );
}

/** Phoenix deposit/withdraw: amount, fee note, confirm → Touch ID (always) → toast with tx link. */
function FundsDialog({ direction, onClose }: { direction: "deposit" | "withdraw" | null; onClose: () => void }) {
  const [asset, setAsset] = useState<FundsAsset>("USDC");
  const [amount, setAmount] = useState("");
  const [pending, setPending] = useState(false);
  const valid = /^\d+(\.\d+)?$/.test(amount) && Number(amount) > 0;
  const title = direction === "withdraw" ? "Withdraw from Phoenix" : "Deposit to Phoenix";
  const submit = async () => {
    if (!direction || !valid || pending) return;
    setPending(true);
    const ok = await movePhoenixFunds(direction, asset, amount);
    setPending(false);
    if (ok) {
      setAmount("");
      onClose();
    }
  };
  return (
    <Dialog open={direction !== null} onOpenChange={(o) => !o && !pending && onClose()}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{PHOENIX_FUNDS_NOTE}</DialogDescription>
        </DialogHeader>
        <div className="flex gap-2">
          <Input inputMode="decimal" placeholder="Amount" aria-label="Amount" value={amount} onChange={(e) => setAmount(e.target.value.trim())} />
          <Select value={asset} onValueChange={(v) => setAsset(v as FundsAsset)}>
            <SelectTrigger className="w-24" aria-label="Asset"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="USDC">USDC</SelectItem>
              <SelectItem value="SOL">SOL</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <DialogFooter>
          <Button variant="ghost" disabled={pending} onClick={onClose}>Cancel</Button>
          <Button disabled={!valid || pending} onClick={submit}>{pending ? "Signing…" : direction === "withdraw" ? "Withdraw" : "Deposit"}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function WithdrawForm({ disabled }: { disabled: boolean }) {
  const [amount, setAmount] = useState("");
  const [running, setRunning] = useState(false);
  const valid = /^\d+(\.\d{1,6})?$/.test(amount) && Number(amount) >= 1;
  const submit = async () => {
    setRunning(true);
    if (await withdrawPacifica(amount)) setAmount("");
    setRunning(false);
  };
  return (
    <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); if (valid) void submit(); }}>
      <Input value={amount} onChange={(e) => setAmount(e.target.value.trim())} placeholder="USDC" inputMode="decimal" aria-label="Withdraw amount (USDC)" className="w-24" disabled={disabled || running} />
      <Button type="submit" variant="secondary" size="sm" disabled={disabled || running || !valid}>
        Withdraw
      </Button>
    </form>
  );
}

type ToggleSetting = "compact" | "colorblind" | "fillSound";

type ToggleRow = { setting: ToggleSetting; label: string; hint: string };

const APPEARANCE_TOGGLES: ToggleRow[] = [
  { setting: "compact", label: "Compact density", hint: "Tighter rows and widget headers" },
  { setting: "colorblind", label: "Colorblind palette", hint: "Blue / orange instead of green / red" },
  { setting: "fillSound", label: "Fill sound", hint: "Short beep when an order fills" },
];

function AppearanceTab() {
  return (
    <div className="flex flex-col gap-1">
      {APPEARANCE_TOGGLES.map((t) => (
        <SettingSwitch key={t.setting} {...t} />
      ))}
    </div>
  );
}

function SettingSwitch({ setting, label, hint }: ToggleRow) {
  const checked = useSettings((s) => s[setting]);
  return (
    <Row label={label} hint={hint}>
      <Switch checked={checked} onCheckedChange={(v) => useSettings.getState().set({ [setting]: v })} aria-label={label} />
    </Row>
  );
}

const GEO_HINT: Record<Venue, string> = {
  phoenix: "Restricted in your region",
  pacifica: "Restricted in your region",
  jupiter_predict: "Buying restricted in your region. Selling and claiming still work.",
};

const ORDER_STATE_LABEL: Record<DevOrderState, string> = {
  none: "None",
  unknown: "Unknown (no confirm)",
  pending: "Pending",
  partially_filled: "Partially filled",
  rejected: "Rejected",
  geo_blocked: "Geo-blocked",
  not_onboarded: "Not onboarded",
  rate_limited: "Rate limited",
  signer: "Touch ID cancelled",
};

function DeveloperTab() {
  const feeds = useMarket((s) => s.feeds);
  const wallet = useAccount((s) => s.wallet);
  const dataSource = useSettings((s) => s.dataSource);
  const dev = source?.dev;
  const [forcedOrder, setForcedOrder] = useState<DevOrderState>(() => dev?.forcedOrder() ?? "none");
  const [forced, setForced] =useState<Partial<Record<(typeof VENUES)[number], DevVenueState>>>({});
  const force = (venue: (typeof VENUES)[number], state: DevVenueState) => {
    dev?.setVenue(venue, state);
    setForced((f) => ({ ...f, [venue]: state }));
  };
  const switchSource = (v: string) => {
    useSettings.getState().set({ dataSource: v as "mock" | "rust" });
    // stores hold the old source's data; a fresh start is the honest switch
    setTimeout(() => location.reload(), 300);
  };
  return (
    <div className="flex flex-col gap-1">
      <Row label="Data source" hint="Mock runs in the browser; Rust needs the desktop app">
        <Select value={dataSource} onValueChange={switchSource}>
          <SelectTrigger className="w-28" aria-label="Data source"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="mock">Mock</SelectItem>
            <SelectItem value="rust">Rust</SelectItem>
          </SelectContent>
        </Select>
      </Row>
      {dev && (
        <>
          <Row label="Force order result" hint="Every order ends in this state until set back to None">
            <Select value={forcedOrder} onValueChange={(v) => { dev.forceOrder(v as DevOrderState); setForcedOrder(v as DevOrderState); }}>
              <SelectTrigger className="w-40" aria-label="Force order result"><SelectValue /></SelectTrigger>
              <SelectContent>
                {DEV_ORDER_STATES.map((s) => (
                  <SelectItem key={s} value={s}>{ORDER_STATE_LABEL[s]}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Row>
          <p className="py-2 text-[11px] text-muted-foreground">Simulate feed states to check every widget state.</p>
          {VENUES.map((venue) => (
            <Row key={venue} label={VENUE_LABEL[venue]} hint={forced[venue] === "frozen" ? "Frozen (goes stale after 10s)" : feeds[venue].status}>
              <div className="flex gap-1">
                <Button variant="secondary" size="xs" onClick={() => force(venue, "frozen")}>Freeze</Button>
                <Button variant="secondary" size="xs" onClick={() => force(venue, "error")}>Break</Button>
                <Button variant="secondary" size="xs" onClick={() => force(venue, "live")}>Reconnect</Button>
              </div>
            </Row>
          ))}
        </>
      )}
      <Row label="Wallet" hint={wallet.kind !== "none" ? "Connected" : "None (account widgets ask to connect)"}>
        <Button variant="secondary" size="xs" disabled={wallet.kind === "none"} onClick={() => void removeWallet()}>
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
