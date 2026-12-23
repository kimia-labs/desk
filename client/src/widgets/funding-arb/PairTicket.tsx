import { useState } from "react";
import { IconLoader2 } from "@tabler/icons-react";
import { MarketName } from "@/components/MarketName";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { Switch } from "@/components/ui/switch";
import { tickerSub, useSubs } from "@/data/connect";
import { source, toErrorDto } from "@/data/source";
import type { PairSpec, PairState } from "@/gen";
import { formatNumber, formatPct, formatUsd } from "@/lib/format";
import { feeOf, holdLabel, quote, spotLeg, type ArbRow } from "@/lib/pairs";
import { authorize } from "@/lib/touchId";
import { decimal, floorToStep, stepDecimals } from "@/lib/trading";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Market } from "@/model";
import { useMarket } from "@/store/market";
import { putPair } from "@/store/pairs";
import { Segmented } from "@/widgets/order-ticket/fields";

const DEFAULT_SLIPPAGE_BPS = "30";
const MAX_SLIPPAGE_BPS = 500;
const BASE_DECIMALS = 6;

type Unit = "usd" | "base";
type Leg = { market: Market; side: "long" | "short"; price?: number; notional: number; fee: number; margin: number };

/** Funding-arb pair: size, leverage, slippage → preview both legs → review → pairOpen. */
export function PairTicket({ row, holdHours, onClose }: { row: ArbRow | null; holdHours: number; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  return (
    <Dialog open={row !== null} onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent showCloseButton={!busy} className="sm:max-w-md">
        {row && <TicketBody key={row.coin} row={row} holdHours={holdHours} busy={busy} setBusy={setBusy} onClose={onClose} />}
      </DialogContent>
    </Dialog>
  );
}

const usePrice = (m: Market) => useMarket((s) => s.tickers[m.id]?.mark ?? s.tickers[m.id]?.last);

type BodyProps = { row: ArbRow; holdHours: number; busy: boolean; setBusy: (b: boolean) => void; onClose: () => void };

function TicketBody({ row, holdHours, busy, setBusy, onClose }: BodyProps) {
  const { short, coin } = row;
  const [spot, setSpot] = useState<{ market: Market; coinId: string } | "loading" | null>(null);
  const spotLong = typeof spot === "object" && spot !== null ? spot : null;
  const long = spotLong?.market ?? row.long;
  useSubs(spotLong ? [tickerSub(long)] : []);
  const [unit, setUnit] = useState<Unit>("usd");
  const [amount, setAmount] = useState("");
  const [leverage, setLeverage] = useState("1");
  const [slippage, setSlippage] = useState(DEFAULT_SLIPPAGE_BPS);
  const [autoClose, setAutoClose] = useState(false);
  const [step, setStep] = useState<"edit" | "review">("edit");
  const [result, setResult] = useState<PairState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const longPrice = usePrice(long);
  const shortPrice = usePrice(short);

  const maxLeverage = Math.min(long.maxLeverage ?? Infinity, short.maxLeverage ?? Infinity);
  const lot = Math.max(long.lot ?? 0, short.lot ?? 0);
  const refPrice = longPrice && shortPrice ? (longPrice + shortPrice) / 2 : undefined;
  const rawBase = unit === "base" ? Number(amount) : refPrice ? Number(amount) / refPrice : 0;
  const base = lot > 0 ? floorToStep(rawBase, lot) : rawBase;
  const size = decimal(base, stepDecimals(lot || undefined, BASE_DECIMALS));
  const lev = Number(leverage);
  const shortRate = short.id === row.pacifica.id ? row.pacificaRate : row.phoenixRate;
  const netApr = spotLong ? (shortRate === undefined ? undefined : quote(0, shortRate, feeOf(long), feeOf(short), holdHours).netApr) : row.quote?.netApr;
  const legs: Leg[] = [
    legPreview(long, "long", longPrice, base, spotLong ? 1 : lev),
    legPreview(short, "short", shortPrice, base, lev),
  ];
  const reason = spot === "loading" ? "Finding the Solana token" : ticketError({ legs, base, lev, maxLeverage, slippage: Number(slippage), amount });

  const toggleSpot = async (on: boolean) => {
    setError(null);
    if (!on) return setSpot(null);
    setSpot("loading");
    try {
      setSpot(await spotLeg(coin, source));
    } catch (e) {
      setSpot(null);
      setError(toErrorDto(e).message);
    }
  };

  const confirm = async () => {
    setBusy(true);
    setError(null);
    try {
      if (!(await authorize(`Open ${coin} funding pair`))) return setError("Cancelled");
      const spec: PairSpec = {
        long: { venue: long.venue, symbol: long.symbol },
        short: { venue: short.venue, symbol: short.symbol },
        size,
        leverage: lev,
        maxSlippageBps: Number(slippage),
        autoClose,
        coinId: spotLong?.coinId ?? null,
      };
      const pair = await source.pairOpen(spec);
      putPair(pair);
      setResult(pair);
    } catch (e) {
      const err = toErrorDto(e);
      setError(err.kind === "unknown" ? `${err.message}. It may have gone through: check Positions before trying again.` : err.message);
    } finally {
      setBusy(false);
    }
  };

  if (result) return <ResultView pair={result} coin={coin} onClose={onClose} />;

  return (
    <>
      <DialogHeader>
        <DialogTitle>Open {coin} funding pair</DialogTitle>
        <DialogDescription>
          Long {VENUE_LABEL[long.venue]}, short {VENUE_LABEL[short.venue]}. Net APR ({holdLabel(holdHours)} hold){" "}
          <span className="tabular-nums">{netApr === undefined ? "—" : formatPct(netApr)}</span>.
        </DialogDescription>
      </DialogHeader>

      {step === "edit" ? (
        <form
          className="flex flex-col gap-3 text-[12px]"
          onSubmit={(e) => {
            e.preventDefault();
            if (!reason) setStep("review");
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="pair-size">Size per leg</Label>
            <div className="flex gap-2">
              <div className="min-w-0 flex-1">
                <NumericInput
                  id="pair-size"
                  decimals={unit === "usd" ? 2 : BASE_DECIMALS}
                  placeholder={unit === "usd" ? "USD" : coin}
                  value={amount}
                  onChange={setAmount}
                  className="tabular-nums"
                />
              </div>
              <div className="w-28">
                <Segmented
                  label="Size unit"
                  value={unit}
                  onChange={(v) => {
                    setUnit(v as Unit);
                    setAmount("");
                  }}
                  items={[
                    { value: "usd", label: "USD" },
                    { value: "base", label: coin },
                  ]}
                />
              </div>
            </div>
            {unit === "usd" && base > 0 && (
              <p className="text-muted-foreground">
                ≈ <span className="tabular-nums">{size}</span> {coin} per leg
              </p>
            )}
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="pair-leverage">Leverage (1–{Number.isFinite(maxLeverage) ? maxLeverage : "∞"}x)</Label>
              <NumericInput id="pair-leverage" decimals={0} value={leverage} onChange={setLeverage} className="tabular-nums" />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="pair-slippage">Max slippage (bps)</Label>
              <NumericInput id="pair-slippage" decimals={0} value={slippage} onChange={setSlippage} className="tabular-nums" />
            </div>
          </div>
          <div className="flex items-center justify-between gap-2">
            <Label htmlFor="pair-spot">Long spot on Solana (Jupiter swap)</Label>
            <Switch id="pair-spot" checked={spot !== null} disabled={spot === "loading"} onCheckedChange={toggleSpot} />
          </div>
          {error && step === "edit" && (
            <p role="alert" className="text-neg">
              {error}
            </p>
          )}
          <div className="flex items-center justify-between gap-2">
            <Label htmlFor="pair-auto-close">Auto-close when the funding spread flips</Label>
            <Switch id="pair-auto-close" checked={autoClose} onCheckedChange={setAutoClose} />
          </div>
          <LegsPreview legs={legs} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={reason !== null}>
              {(amount !== "" && reason) || "Review"}
            </Button>
          </DialogFooter>
        </form>
      ) : (
        <div className="flex flex-col gap-3 text-[12px]">
          <dl className="grid grid-cols-2 gap-y-1">
            <dt className="text-muted-foreground">Size per leg</dt>
            <dd className="text-right tabular-nums">
              {size} {coin}
            </dd>
            <dt className="text-muted-foreground">Leverage</dt>
            <dd className="text-right tabular-nums">{lev}x</dd>
            <dt className="text-muted-foreground">Max slippage</dt>
            <dd className="text-right tabular-nums">{slippage} bps</dd>
            <dt className="text-muted-foreground">Auto-close on flip</dt>
            <dd className="text-right tabular-nums">{autoClose ? "On" : "Off"}</dd>
          </dl>
          <LegsPreview legs={legs} />
          <p className="text-muted-foreground">Both venues are checked first; nothing is sent if a check fails. Then both legs go out at once as market orders.</p>
          {error && (
            <p role="alert" className="text-neg">
              {error}
            </p>
          )}
          <DialogFooter>
            <Button variant="ghost" disabled={busy} onClick={() => setStep("edit")}>
              Back
            </Button>
            <Button disabled={busy} onClick={confirm}>
              {busy && <IconLoader2 className="animate-spin" aria-hidden />}
              {busy ? "Opening…" : "Confirm"}
            </Button>
          </DialogFooter>
        </div>
      )}
    </>
  );
}

function legPreview(market: Market, side: Leg["side"], price: number | undefined, base: number, leverage: number): Leg {
  const notional = price ? base * price : 0;
  return { market, side, price, notional, fee: notional * feeOf(market), margin: leverage >= 1 ? notional / leverage : 0 };
}

function ticketError(p: { legs: Leg[]; base: number; lev: number; maxLeverage: number; slippage: number; amount: string }): string | null {
  if (p.legs.some((l) => !l.price)) return "Waiting for prices";
  if (!(Number(p.amount) > 0)) return "Enter a size";
  if (!(p.base > 0)) return "Size rounds to 0 lots";
  for (const { market, notional } of p.legs) {
    if (market.minNotionalUsd && notional < market.minNotionalUsd) return `${VENUE_LABEL[market.venue]} minimum is ${formatUsd(market.minNotionalUsd, 0)} per leg`;
    if (market.minSize && p.base < market.minSize) return `${VENUE_LABEL[market.venue]} minimum is ${market.minSize} ${market.symbol}`;
  }
  if (!Number.isInteger(p.lev) || p.lev < 1 || p.lev > p.maxLeverage) return `Leverage 1–${p.maxLeverage}x`;
  if (!(p.slippage >= 1 && p.slippage <= MAX_SLIPPAGE_BPS)) return `Slippage 1–${MAX_SLIPPAGE_BPS} bps`;
  return null;
}

function LegsPreview({ legs }: { legs: Leg[] }) {
  return (
    <table className="w-full">
      <thead className="border-b border-line">
        <tr className="text-muted-foreground">
          <th className="py-1 text-left font-normal">Leg</th>
          <th className="py-1 text-right font-normal">Est. price</th>
          <th className="py-1 text-right font-normal">Notional</th>
          <th className="py-1 text-right font-normal">Fee</th>
          <th className="py-1 text-right font-normal">Margin</th>
        </tr>
      </thead>
      <tbody>
        {legs.map((l) => (
          <tr key={l.side}>
            <td className="py-1">
              <span className="inline-flex items-center gap-1.5">
                <span className={l.side === "long" ? "text-pos" : "text-neg"}>{l.side === "long" ? "Long" : "Short"}</span>
                <MarketName venue={l.market.venue} symbol={l.market.symbol}>
                  {l.market.kind === "spot" ? l.market.name : l.market.symbol}
                </MarketName>
              </span>
            </td>
            <td className="py-1 text-right tabular-nums">{l.price ? formatNumber(l.price, l.market.decimals) : "—"}</td>
            <td className="py-1 text-right tabular-nums">{formatUsd(l.notional)}</td>
            <td className="py-1 text-right tabular-nums">{formatUsd(l.fee)}</td>
            <td className="py-1 text-right tabular-nums">{formatUsd(l.margin)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

const RESULT: Record<PairState["status"], { title: string; tone: string }> = {
  open: { title: "Pair open", tone: "text-pos" },
  opening: { title: "Opening", tone: "text-muted-foreground" },
  closing: { title: "Closing", tone: "text-muted-foreground" },
  closed: { title: "Closed", tone: "text-muted-foreground" },
  failed: { title: "Pair failed", tone: "text-neg" },
  unhedged: { title: "Unhedged: only one leg filled", tone: "text-neg" },
};

function ResultView({ pair, coin, onClose }: { pair: PairState; coin: string; onClose: () => void }) {
  const { title, tone } = RESULT[pair.status];
  return (
    <>
      <DialogHeader>
        <DialogTitle className={cn(tone)}>{title}</DialogTitle>
        <DialogDescription>
          {pair.status === "unhedged"
            ? `${coin} is exposed on one venue. Close both from Positions now.`
            : pair.status === "failed"
              ? "Nothing is held."
              : `Long ${pair.long.size} on ${VENUE_LABEL[pair.long.venue]}, short ${pair.short.size} on ${VENUE_LABEL[pair.short.venue]}. Track it in Positions.`}
        </DialogDescription>
      </DialogHeader>
      {pair.message && (
        <p role="status" className="text-[12px] text-muted-foreground">
          {pair.message}
        </p>
      )}
      <DialogFooter>
        <Button onClick={onClose}>Done</Button>
      </DialogFooter>
    </>
  );
}
