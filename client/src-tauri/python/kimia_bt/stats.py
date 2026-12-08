"""Run statistics from the equity curve and trades. Pure stdlib so it is easy to check by hand."""

import math
from dataclasses import dataclass

SECONDS_PER_YEAR = 365 * 86_400  # perps trade around the clock
MIN_CAGR_DAYS = 30  # annualising less than a month is noise


@dataclass(frozen=True)
class Trade:
    market: str
    side: str  # "long" | "short"
    size: float
    entry_time: int
    entry_price: float
    exit_time: int | None
    exit_price: float | None
    pnl: float  # net of fees and funding
    fees: float
    funding: float  # + = earned
    liquidated: bool = False

    def to_json(self) -> dict:
        return {
            "market": self.market, "side": self.side, "size": self.size,
            "entryTime": self.entry_time, "entryPrice": self.entry_price,
            "exitTime": self.exit_time, "exitPrice": self.exit_price,
            "pnl": self.pnl, "fees": self.fees, "funding": self.funding,
            "liquidated": self.liquidated,
        }


def compute(capital: float, equity: list[tuple[int, float]], trades: list[Trade],
            bar_seconds: int, bars_in_market: int) -> dict:
    """`equity`: (unix s, equity) per bar. `bars_in_market`: bars with a position open."""
    final = equity[-1][1] if equity else capital
    returns = _returns([e for _, e in equity])
    per_year = math.sqrt(SECONDS_PER_YEAR / bar_seconds)
    closed = [t for t in trades if t.exit_time is not None]
    return {
        "netPnl": final - capital,
        "returnPct": (final - capital) / capital,
        "cagr": _cagr(capital, final, equity),
        "maxDrawdown": max_drawdown([e for _, e in equity]),
        "sharpe": _ratio(_mean(returns), _std(returns), per_year),
        "sortino": _ratio(_mean(returns), _downside(returns), per_year),
        "winRate": sum(t.pnl > 0 for t in closed) / len(closed) if closed else None,
        "profitFactor": _profit_factor(closed),
        "trades": len(trades),
        "fees": sum(t.fees for t in trades),
        "funding": sum(t.funding for t in trades),
        "exposure": bars_in_market / len(equity) if equity else 0.0,
    }


def max_drawdown(equity: list[float]) -> float:
    peak, worst = -math.inf, 0.0
    for e in equity:
        peak = max(peak, e)
        if peak > 0:
            worst = max(worst, (peak - e) / peak)
    return worst


def _returns(equity: list[float]) -> list[float]:
    return [b / a - 1 for a, b in zip(equity, equity[1:]) if a > 0]


def _cagr(capital: float, final: float, equity: list[tuple[int, float]]) -> float | None:
    if len(equity) < 2 or final <= 0:
        return None
    seconds = equity[-1][0] - equity[0][0]
    if seconds < MIN_CAGR_DAYS * 86_400:
        return None
    return (final / capital) ** (SECONDS_PER_YEAR / seconds) - 1


def _profit_factor(closed: list[Trade]) -> float | None:
    loss = -sum(t.pnl for t in closed if t.pnl < 0)
    return sum(t.pnl for t in closed if t.pnl > 0) / loss if loss > 0 else None


def _mean(xs: list[float]) -> float:
    return sum(xs) / len(xs) if xs else 0.0


def _std(xs: list[float]) -> float:
    if len(xs) < 2:
        return 0.0
    m = _mean(xs)
    return math.sqrt(sum((x - m) ** 2 for x in xs) / (len(xs) - 1))


def _downside(xs: list[float]) -> float:
    return math.sqrt(sum(min(x, 0.0) ** 2 for x in xs) / len(xs)) if xs else 0.0


def _ratio(mean: float, spread: float, per_year: float) -> float | None:
    return mean / spread * per_year if spread > 0 else None
