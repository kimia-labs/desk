"""Reads the run folder the desk writes (see crates/backtest/src/lib.rs for the contract)."""

import csv
import json
from dataclasses import dataclass
from pathlib import Path

DATA_DIR = "data"


@dataclass(frozen=True)
class Bar:
    time: int  # unix s, bar open
    open: float
    high: float
    low: float
    close: float
    volume: float


@dataclass(frozen=True)
class Costs:
    taker_fee: float  # fraction of notional
    maker_fee: float
    maint_margin: float  # equity below maint_margin x notional is liquidated


@dataclass(frozen=True)
class MarketData:
    id: str  # "pacifica:BTC"
    venue: str
    symbol: str
    spot: bool  # long only
    tick: float
    lot: float
    costs: Costs
    bars: list[Bar]
    funding: list[tuple[int, float]]  # (unix ms, hourly rate; + = longs pay)


@dataclass(frozen=True)
class Spec:
    strategy: str
    markets: list[str]
    interval: str
    start: int  # unix s
    end: int
    capital: float
    slippage_bps: float


@dataclass(frozen=True)
class Run:
    dir: Path
    spec: Spec
    markets: list[MarketData]  # in spec order; markets[0] is the traded one
    # Paper/live only (unix s): bars before this one warm the strategy up and place no orders.
    live_from: int | None = None

    @property
    def strategy_path(self) -> Path:
        return self.dir / "strategy.py"


# Used when a venue publishes no fees: Pacifica's base tier, half of 1/max_leverage maintenance.
FALLBACK_COSTS = Costs(taker_fee=0.0004, maker_fee=0.00015, maint_margin=0.01)


def load(run_dir: Path) -> Run:
    raw = json.loads((run_dir / "spec.json").read_text())
    s = raw["spec"]
    spec = Spec(
        strategy=s["strategy"],
        markets=list(s["markets"]),
        interval=s["interval"],
        start=int(s["from"]),
        end=int(s["to"]),
        capital=float(s["capital"]),
        slippage_bps=float(s["slippageBps"]),
    )
    markets = [_market(run_dir, m) for m in raw["markets"]]
    return Run(dir=run_dir, spec=spec, markets=markets, live_from=raw.get("liveFrom"))


def _market(run_dir: Path, m: dict) -> MarketData:
    stem = run_dir / DATA_DIR / m["id"].replace(":", "-")
    c = m.get("costs")
    costs = Costs(c["takerFee"], c["makerFee"], c["maintMargin"]) if c else FALLBACK_COSTS
    spot = m.get("kind") == "spot"
    return MarketData(
        id=m["id"],
        venue=m["venue"],
        symbol=m["symbol"],
        spot=spot,
        tick=10.0 ** -int(m["decimals"]) if spot else float(m["tick"]),
        lot=float(m.get("lot") or m["tick"]),
        costs=costs,
        bars=_bars(stem.with_suffix(".csv")),
        funding=_funding(stem.with_suffix(".funding.csv")),
    )


def _bars(path: Path) -> list[Bar]:
    with path.open(newline="") as f:
        return [
            Bar(int(r["time"]), float(r["open"]), float(r["high"]), float(r["low"]),
                float(r["close"]), float(r["volume"]))
            for r in csv.DictReader(f)
        ]


def _funding(path: Path) -> list[tuple[int, float]]:
    if not path.exists():
        return []
    with path.open(newline="") as f:
        return [(int(r["time"]), float(r["rate"])) for r in csv.DictReader(f)]
