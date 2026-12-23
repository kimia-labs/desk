"""
@pyne
MACD trend: trade MACD crosses, but only in the direction of the long average.
"""
from pynecore.lib import close, input, script, strategy, ta


@script.strategy(
    "MACD trend",
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=100,
)
def main(
    fast=input.int(12, "Fast length", minval=1),
    slow=input.int(26, "Slow length", minval=2),
    smooth=input.int(9, "Signal length", minval=1),
    trend=input.int(100, "Trend average", minval=2),
):
    macd, signal, _hist = ta.macd(close, fast, slow, smooth)
    average = ta.ema(close, trend)
    up = ta.crossover(macd, signal)
    down = ta.crossunder(macd, signal)
    if down and strategy.position_size > 0:
        strategy.close("Long")
    if up and strategy.position_size < 0:
        strategy.close("Short")
    if up and close > average:
        strategy.entry("Long", strategy.long)
    if down and close < average:
        strategy.entry("Short", strategy.short)
