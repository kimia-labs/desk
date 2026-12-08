"""
@pyne
Funding carry: short while longs keep paying a high funding rate, long while shorts do,
flat otherwise. Earns funding; price moves are the risk. Use 1h bars.
"""
from pynecore.lib import input, script, strategy, ta

from kimia_bt import kimia


@script.strategy(
    "Funding carry",
    default_qty_type=strategy.percent_of_equity,
    default_qty_value=100,
)
def main(
    hours=input.int(24, "Average over (bars)", minval=1),
    threshold=input.float(0.005, "Enter above (% per hour)"),
):
    avg = ta.sma(kimia.funding_rate(), hours) * 100  # % per hour
    if avg > threshold:
        strategy.entry("Short", strategy.short)  # longs pay: collect as a short
    elif avg < -threshold:
        strategy.entry("Long", strategy.long)
    elif strategy.position_size != 0:
        strategy.close_all()
