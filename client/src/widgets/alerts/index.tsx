import { useEffect, useMemo, useRef, useState } from "react";
import { IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { NumericInput } from "@/components/ui/numeric-input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Toggle } from "@/components/ui/toggle";
import { WidgetEmpty } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { active, fired, type AlertKind, type AlertRule } from "@/lib/alertRules";
import { formatNumber, formatTimeAgo } from "@/lib/format";
import { DEFAULT_HOLD_HOURS, arbRows } from "@/lib/pairs";
import { useNow } from "@/lib/useNow";
import type { Market, MarketRef, Sub } from "@/model";
import { usePositions } from "@/store/account";
import { addRule, pushAlert, removeRule, useAlerts } from "@/store/alerts";
import { findMarket, marketById, useMarket } from "@/store/market";
import { useSampledTickers } from "@/store/useSampledTickers";
import type { WidgetModule } from "@/widgets/types";

type Config = Record<string, never>;

const KIND_LABEL: Record<AlertKind, string> = { price: "Price cross", funding: "Funding APR spread", whale: "Whale trade", launch: "Launch / graduation", liquidation: "Liquidation" };

function describe(r: AlertRule): string {
  switch (r.kind) {
    case "price":
      return `${r.label} ${r.above ? "above" : "below"} ${r.px}`;
    case "funding":
      return `Funding spread ≥ ${formatNumber(r.minApr * 100)}% APR`;
    case "whale":
      return `${r.label} trade ≥ $${r.minUsd}`;
    case "launch":
      return r.graduatedOnly ? "Graduations" : "Launches and graduations";
    case "liquidation":
      return `Perp within ${formatNumber(r.distance * 100)}% of liquidation`;
  }
}

function subsFor(rules: AlertRule[], markets: Market[]): Sub[] {
  return rules.flatMap((r): Sub[] => {
    const m = "marketId" in r ? marketById(r.marketId) : undefined;
    if (r.kind === "price" && m) return [tickerSub(m)];
    if (r.kind === "whale" && m) return [{ type: "trades", venue: m.venue, symbol: m.symbol }];
    if (r.kind === "launch") return [{ type: "launches" }];
    if (r.kind === "funding") return arbRows(markets, {}, DEFAULT_HOLD_HOURS).flatMap((a) => [tickerSub(a.pacifica), tickerSub(a.phoenix)]);
    return [];
  });
}

// shortcut: rules run only while an Alerts widget is mounted; move to App if users want always-on.
function useRuleEngine(rules: AlertRule[]) {
  const markets = useMarket((s) => s.markets);
  useSubs(useMemo(() => subsFor(rules, markets), [rules, markets]));
  const tickers = useSampledTickers();
  const trades = useMarket((s) => s.trades);
  const launches = useMarket((s) => s.launches);
  const positions = usePositions();
  const since = useRef(Date.now());
  const last = useRef(new Map<string, Map<string, string>>());

  useEffect(() => {
    const arb = rules.some((r) => r.kind === "funding") ? arbRows(markets, tickers, DEFAULT_HOLD_HOURS) : [];
    const snap = { since: since.current, tickers, arb, trades, launches, positions };
    const next = new Map<string, Map<string, string>>();
    for (const rule of rules) {
      const now = active(rule, snap);
      const before = last.current.get(rule.id);
      // first pass per rule only primes: conditions already true at add/mount don't fire
      if (before) for (const [key, text] of fired(before, now)) pushAlert(rule.kind, key, text);
      next.set(rule.id, now);
    }
    last.current = next;
  }, [rules, markets, tickers, trades, launches, positions]);
}

function AddRule({ market }: { market?: MarketRef }) {
  const [kind, setKind] = useState<AlertKind>("price");
  const [value, setValue] = useState("");
  const [flag, setFlag] = useState(true);
  const m = market && market.venue !== "merged" ? findMarket(market) : undefined;
  const needsMarket = kind === "price" || kind === "whale";
  const n = Number(value);
  const valid = kind === "launch" || (value !== "" && n > 0);

  const add = () => {
    const id = crypto.randomUUID();
    if (kind === "price" && m) addRule({ id, kind, marketId: m.id, label: m.name, above: flag, px: n });
    else if (kind === "whale" && m) addRule({ id, kind, marketId: m.id, label: m.name, minUsd: n });
    else if (kind === "funding") addRule({ id, kind, minApr: n / 100 });
    else if (kind === "liquidation") addRule({ id, kind, distance: n / 100 });
    else if (kind === "launch") addRule({ id, kind, graduatedOnly: flag });
    setValue("");
  };

  const placeholder = { price: "Price", funding: "Min APR %", whale: "Min USD", liquidation: "Distance %", launch: "" }[kind];
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-1 px-3 pt-2 pb-1">
      <Select value={kind} onValueChange={(k) => setKind(k as AlertKind)}>
        <SelectTrigger size="sm" aria-label="Rule" className="w-40">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {Object.entries(KIND_LABEL).map(([k, label]) => (
            <SelectItem key={k} value={k}>
              {label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      {(kind === "price" || kind === "launch") && (
        <Toggle size="sm" variant="outline" pressed={flag} onPressedChange={setFlag} className="text-[11px]">
          {kind === "price" ? (flag ? "Above" : "Below") : "Graduated only"}
        </Toggle>
      )}
      {kind !== "launch" && <NumericInput aria-label={placeholder} placeholder={placeholder} value={value} onChange={setValue} className="h-7 w-24" />}
      <Button size="sm" variant="secondary" disabled={!valid || (needsMarket && !m)} title={needsMarket && !m ? "Pick a market in the header" : undefined} onClick={add}>
        Add{needsMarket && m ? ` for ${m.name}` : ""}
      </Button>
    </div>
  );
}

function View({ market }: { market: MarketRef }) {
  const rules = useAlerts((s) => s.rules);
  const history = useAlerts((s) => s.history);
  const now = useNow();
  useRuleEngine(rules);

  return (
    <div className="flex h-full flex-col text-[12px]">
      <AddRule market={market} />
      <ul className="shrink-0 border-b border-line">
        {rules.map((r) => (
          <li key={r.id} className="flex items-center gap-2 px-3 py-1">
            <span className="min-w-0 flex-1 truncate">{describe(r)}</span>
            <Button size="icon-xs" variant="ghost" aria-label={`Remove ${describe(r)}`} onClick={() => removeRule(r.id)}>
              <IconX />
            </Button>
          </li>
        ))}
      </ul>
      {history.length === 0 ? (
        <WidgetEmpty message={rules.length ? "No alerts yet." : "Add a rule to get alerts."} />
      ) : (
        <ul className="min-h-0 flex-1 overflow-y-auto">
          {history.map((a) => (
            <li key={`${a.key}:${a.at}`} className="flex items-center gap-2 px-3 py-1">
              <span className="w-[5ch] text-right font-mono text-muted-foreground tabular-nums">{formatTimeAgo(a.at, now)}</span>
              <span className="min-w-0 flex-1 truncate">{a.text}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

const alerts: WidgetModule<Config> = {
  type: "alerts",
  title: "Alerts",
  group: "Tools",
  usesMarket: true,
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Price and whale rules use the header market. Rules run while this widget is open; repeats within 60 s are dropped.</p>,
  View,
};

export default alerts;
