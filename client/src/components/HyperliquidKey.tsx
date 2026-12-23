import { useEffect, useState } from "react";
import { toast } from "sonner";
import { IconCopy, IconExternalLink } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { PasswordInput } from "@/components/PasswordInput";
import { source, toErrorDto } from "@/data/source";
import type { HyperliquidCheck } from "@/gen";
import { shortKey } from "@/lib/format";
import { openExternal } from "@/lib/persist";
import { startPoll } from "@/lib/usePoll";
import { HYPERLIQUID_API_URL, linkedHyperliquid } from "@/lib/venueSetup";
import type { WalletStatus } from "@/model";
import { setWallet, useAccount } from "@/store/account";

const CHECK_EVERY_MS = 4_000;
/** Approving takes a minute or so; after this the address or account is the likely problem. */
const SLOW_AFTER_MS = 120_000;

/**
 * Links a Hyperliquid API wallet: Desk makes the key, the user approves its address on
 * Hyperliquid, and this links it once the venue says so. Used by Settings → Venues and the
 * ticket's setup step.
 */
export function HyperliquidKey() {
  const canSign = useAccount((s) => s.wallet.kind === "key");
  const address = useAccount((s) => s.wallet.hyperliquidPending);
  const [isPasting, setPasting] = useState(false);
  const [isStarting, setStarting] = useState(false);

  const start = async () => {
    setStarting(true);
    try {
      setWallet(await source.hyperliquidStart());
    } catch (e) {
      toast.error("API wallet not created", { description: toErrorDto(e).message });
    }
    setStarting(false);
  };

  return (
    <div className="flex w-full flex-col gap-2 text-[12px]">
      {address ? (
        <Approve key={address} address={address} onNewKey={start} />
      ) : (
        <>
          <p className="text-muted-foreground">
            Desk makes a trading-only key on this Mac. You approve its address on Hyperliquid; it can trade but not withdraw.
          </p>
          <Button type="button" disabled={!canSign || isStarting} onClick={start}>
            {isStarting ? "Creating…" : "Set up Hyperliquid"}
          </Button>
        </>
      )}
      {!canSign && <p className="text-muted-foreground">Connect a wallet that can sign first.</p>}
      {isPasting ? (
        <PasteKey disabled={!canSign} />
      ) : (
        <Button type="button" variant="ghost" size="xs" className="self-start" onClick={() => setPasting(true)}>
          Paste an API wallet key instead
        </Button>
      )}
    </div>
  );
}

/** Shows the address to approve and asks Hyperliquid about it until it is linked. */
function Approve({ address, onNewKey }: { address: string; onNewKey: () => void }) {
  const [check, setCheck] = useState<HyperliquidCheck>({ state: "waiting" });
  const [error, setError] = useState<string>();
  const [since] = useState(Date.now);
  const isWaiting = check.state === "waiting";

  const ask = async (acceptAccount?: string) => {
    try {
      const next = await source.hyperliquidCheck(acceptAccount);
      setError(undefined);
      setCheck(next);
      if (next.state === "linked") linkedHyperliquid(next.wallet);
    } catch (e) {
      setError(toErrorDto(e).message);
    }
  };
  useEffect(() => (isWaiting ? startPoll(() => ask(), CHECK_EVERY_MS) : undefined), [isWaiting]);

  const copy = async () => {
    await navigator.clipboard.writeText(address);
    toast.success("API wallet address copied");
  };

  return (
    <>
      <ol className="list-decimal space-y-1 pl-4 text-muted-foreground">
        <li>Open Hyperliquid's API page and connect the wallet you trade with there. The account needs a deposit first.</li>
        <li>Paste this address as the API wallet address, give it a name, and authorize it.</li>
        <li>Come back here. Desk links it by itself.</li>
      </ol>
      <code className="rounded-md bg-panel-2/60 px-2 py-1.5 font-mono text-[11px] break-all select-text">{address}</code>
      <div className="flex flex-wrap gap-1.5">
        <Button type="button" variant="secondary" size="sm" onClick={copy}>
          Copy address <IconCopy aria-hidden />
        </Button>
        <Button type="button" variant="secondary" size="sm" onClick={() => void openExternal(HYPERLIQUID_API_URL)}>
          Open Hyperliquid API page <IconExternalLink aria-hidden />
        </Button>
      </div>
      {isWaiting && (
        <p role="status" className="text-muted-foreground">
          {error
            ? `Couldn't ask Hyperliquid: ${error}. Trying again.`
            : Date.now() - since < SLOW_AFTER_MS
              ? "Waiting for your approval…"
              : "Still not approved. Check that the address on Hyperliquid matches this one exactly, or create a new key."}
        </p>
      )}
      {check.state === "other_account" && (
        <div role="alert" className="flex flex-col gap-1.5">
          <p className="text-warn">
            A different account approved this key: <span className="font-mono break-all select-text">{check.account}</span>. This wallet traded another one before. Use it only if it's yours.
          </p>
          <Button type="button" size="sm" className="self-start" onClick={() => void ask(check.account)}>
            Use {shortKey(check.account)}
          </Button>
        </div>
      )}
      {check.state === "expired" && <p role="alert" className="text-warn">This approval has expired. Create a new key and approve that one.</p>}
      {check.state === "unusable" && (
        <p role="alert" className="text-warn">Hyperliquid has an account at this address, so it can't be an API wallet. Create a new key.</p>
      )}
      <Button type="button" variant="ghost" size="xs" className="self-start" onClick={onNewKey}>
        Create a new key
      </Button>
    </>
  );
}

function PasteKey({ disabled }: { disabled: boolean }) {
  const [secret, setSecret] = useState("");
  const [isLinking, setLinking] = useState(false);
  const link = async () => {
    setLinking(true);
    try {
      const wallet: WalletStatus = await source.hyperliquidLink(secret);
      setSecret("");
      linkedHyperliquid(wallet);
    } catch (e) {
      toast.error("Hyperliquid not linked", { description: toErrorDto(e).message });
    }
    setLinking(false);
  };
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        void link();
      }}
    >
      <p className="text-muted-foreground">The private key of an API wallet you already authorized. Never paste your main wallet's key.</p>
      <div className="flex gap-1.5">
        <PasswordInput
          value={secret}
          onChange={(e) => setSecret(e.target.value)}
          placeholder="API wallet private key (0x…)"
          aria-label="Hyperliquid API wallet private key"
          autoComplete="off"
          disabled={disabled || isLinking}
        />
        <Button type="submit" variant="secondary" disabled={disabled || isLinking || !secret.trim()}>
          {isLinking ? "Checking…" : "Link"}
        </Button>
      </div>
    </form>
  );
}
