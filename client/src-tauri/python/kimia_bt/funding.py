"""Hourly funding: rates settled inside a bar are charged on the position held in that bar."""

import bisect


class FundingClock:
    def __init__(self, rates: list[tuple[int, float]]):
        """`rates`: (unix ms, rate), any order. Rate > 0 means longs pay shorts."""
        ordered = sorted(rates)
        self._times = [t for t, _ in ordered]
        self._rates = [r for _, r in ordered]

    def rate_in(self, start_ms: int, end_ms: int) -> float:
        """Sum of rates settled in [start_ms, end_ms)."""
        lo = bisect.bisect_left(self._times, start_ms)
        hi = bisect.bisect_left(self._times, end_ms)
        return sum(self._rates[lo:hi])


def payment(size: float, price: float, rate: float) -> float:
    """Cash to the trader for one settlement. `size` signed: + long, - short.

    ponytail: one price per bar (its close) for every settlement inside it; exact per hour on
    1h bars, an approximation on 4h/1d. Use per-hour marks if daily-bar carry needs it.
    """
    return -size * price * rate
