"""
@pyne
Supertrend: always in the market, flips when price crosses a volatility (ATR) band.
"""
from pynecore.lib import input, script, strategy, ta


@script.strategy(
    "Supertrend",
    overlay=True,
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=100,
)
def main(
    factor=input.float(3.0, "Band width (ATRs)"),
    length=input.int(10, "ATR length", minval=1),
):
    _line, direction = ta.supertrend(factor, length)
    flip = ta.change(direction)
    if flip < 0:  # Pine: direction -1 = uptrend
        strategy.entry("Long", strategy.long)
    if flip > 0:
        strategy.entry("Short", strategy.short)
