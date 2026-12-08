"""Perp exchange rules the backtest applies on top of PyneCore. Pure functions."""

import statistics


def liquidation_price(size: float, avg_price: float, cash: float, maint_margin: float) -> float | None:
    """Price at which account equity falls to the maintenance requirement (cross margin, one
    position). `size` signed (+ long), `cash` = capital + realised PnL (incl. fees, funding).

    Long:  cash + q(P - p0) = m q P  ->  P = (q p0 - cash) / (q (1 - m))
    Short: cash + q(p0 - P) = m q P  ->  P = (cash + q p0) / (q (1 + m))
    None when the position can't be liquidated (flat, or a long backed by more cash than it's worth).
    """
    q = abs(size)
    if q == 0:
        return None
    if size > 0:
        price = (q * avg_price - cash) / (q * (1 - maint_margin))
        return price if price > 0 else None
    return (cash + q * avg_price) / (q * (1 + maint_margin))


def liquidation_fill(size: float, liq: float, bar_open: float, bar_high: float,
                     bar_low: float) -> float | None:
    """Fill price if this bar reaches `liq`: the liquidation price, or the open if the bar gapped
    through it. None when the bar stays clear."""
    if size > 0 and bar_low <= liq:
        return min(bar_open, liq)
    if size < 0 and bar_high >= liq:
        return max(bar_open, liq)
    return None


def slippage_ticks(closes: list[float], bps: float, tick: float) -> int:
    """PyneCore slips by whole ticks; convert bps at the run's median price.

    ponytail: one tick count for the whole run, so a market that trends 10x drifts from the bps
    asked for. Per-fill bps needs a hook on PyneCore's market fill.
    """
    if not closes or bps <= 0 or tick <= 0:
        return 0
    return max(1, round(statistics.median(closes) * bps / 10_000 / tick))
