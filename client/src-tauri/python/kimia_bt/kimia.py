"""Strategy helpers for data PyneCore doesn't know about.

    from kimia_bt import kimia

    rate = kimia.funding_rate()               # traded market, settled during this bar
    eth = kimia.funding_rate("phoenix:ETH")   # any market of the run
"""

from pynecore import lib

from .funding import FundingClock

_clocks: dict[str, FundingClock] = {}
_traded = ""
_bar_ms = 0


def register(markets, bar_seconds: int) -> None:
    """Engine: makes the run's funding visible to the strategy."""
    global _traded, _bar_ms
    _clocks.clear()
    _clocks.update({m.id: FundingClock(m.funding) for m in markets})
    _traded, _bar_ms = markets[0].id, bar_seconds * 1000


def funding_rate(market: str | None = None) -> float:
    """Sum of hourly rates settled during the current bar (fraction; + = longs pay). Known at
    the bar's close, when the strategy runs, so no look-ahead."""
    clock = _clocks.get(market or _traded)
    if clock is None:
        raise KeyError(f"{market} is not a market of this run: {', '.join(_clocks)}")
    start = int(lib._time)
    return clock.rate_in(start, start + _bar_ms)
