"""
@pyne
Donchian breakout (turtle style): enter on a new high or low, exit on a shorter opposite one.
"""
from pynecore.lib import close, high, input, low, script, strategy, ta


@script.strategy(
    "Donchian breakout",
    overlay=True,
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=100,
)
def main(
    entry=input.int(55, "Entry channel", minval=2),
    exit=input.int(20, "Exit channel", minval=1),
):
    # [1]: channels end on the previous bar, so a close can break them
    top = ta.highest(high[1], entry)
    bottom = ta.lowest(low[1], entry)
    exit_high = ta.highest(high[1], exit)
    exit_low = ta.lowest(low[1], exit)
    if strategy.position_size > 0 and close < exit_low:
        strategy.close("Long")
    if strategy.position_size < 0 and close > exit_high:
        strategy.close("Short")
    if close > top:
        strategy.entry("Long", strategy.long)
    if close < bottom:
        strategy.entry("Short", strategy.short)
