"""
@pyne
Bollinger breakout: long on a close above the upper band, out when price falls back to the middle.
"""
from pynecore.lib import close, input, script, strategy, ta


@script.strategy(
    "Bollinger breakout",
    overlay=True,
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=100,
)
def main(
    length=input.int(20, "Length", minval=2),
    mult=input.float(2.0, "Band width (std devs)"),
):
    middle, upper, _lower = ta.bb(close, length, mult)
    if ta.crossover(close, upper):
        strategy.entry("Long", strategy.long)
    if ta.crossunder(close, middle):
        strategy.close("Long")
