"""
@pyne
SMA cross: long when the fast average crosses above the slow one, short when it crosses below.
"""
from pynecore.lib import close, input, script, strategy, ta


@script.strategy(
    "SMA cross",
    overlay=True,
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=100,
)
def main(
    fast=input.int(20, "Fast length", minval=1),
    slow=input.int(50, "Slow length", minval=2),
):
    fast_ma = ta.sma(close, fast)
    slow_ma = ta.sma(close, slow)
    if ta.crossover(fast_ma, slow_ma):
        strategy.entry("Long", strategy.long)
    if ta.crossunder(fast_ma, slow_ma):
        strategy.entry("Short", strategy.short)
