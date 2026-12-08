"""
@pyne
RSI mean reversion: buy oversold, sell overbought, exit when RSI returns to the middle.
"""
from pynecore.lib import close, input, script, strategy, ta


@script.strategy(
    "RSI mean reversion",
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=50,
)
def main(
    length=input.int(14, "RSI length", minval=2),
    oversold=input.float(30.0, "Oversold"),
    overbought=input.float(70.0, "Overbought"),
):
    rsi = ta.rsi(close, length)
    if ta.crossunder(rsi, oversold):
        strategy.entry("Long", strategy.long)
    if ta.crossover(rsi, overbought):
        strategy.entry("Short", strategy.short)
    if strategy.position_size > 0 and rsi > 50:
        strategy.close("Long")
    if strategy.position_size < 0 and rsi < 50:
        strategy.close("Short")
