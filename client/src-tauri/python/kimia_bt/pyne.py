"""PyneCore adapter. The only module that touches PyneCore internals, so it is pinned to one
version (`PINNED`); `tests/test_engine.py` fails loudly if those internals move.

Patches, installed once per process (one run per process):
- fees: each fill pays the venue's maker rate (resting limit orders) or taker rate (the rest);
- liquidation: after a bar's orders are processed, a position whose maintenance margin is breached
  is closed at the liquidation price (or the open, if the bar gapped through it).
"""

import os
from importlib.metadata import version

os.environ.setdefault("PYNE_SAVE_SCRIPT_TOML", "0")  # don't write .toml next to the strategy

from pynecore import lib  # noqa: E402
from pynecore.core.ohlcv import OHLCVWriter  # noqa: E402
from pynecore.core.script_runner import ScriptRunner  # noqa: E402
from pynecore.core.syminfo import SymInfo  # noqa: E402
from pynecore.lib import strategy as _strategy  # noqa: E402
from pynecore.lib.strategy import Order, SimPosition, _order_type_close  # noqa: E402
from pynecore.types.ohlcv import OHLCV  # noqa: E402

from . import perp  # noqa: E402
from .rundir import Costs, MarketData, Run  # noqa: E402

PINNED = "6.16.3"
LIQUIDATION = "Liquidation"
PERIODS = {"1m": "1", "5m": "5", "15m": "15", "1h": "60", "4h": "240", "1d": "1D"}

_costs: Costs | None = None


def install(costs: Costs) -> None:
    """Applies the traded market's costs to every fill and liquidation in this process."""
    global _costs
    installed = version("pynesys-pynecore")
    if installed != PINNED:
        raise RuntimeError(f"kimia_bt needs pynesys-pynecore {PINNED}, found {installed}")
    if _costs is None:
        SimPosition._fill_order = _with_venue_fee(SimPosition._fill_order)
        SimPosition.process_orders = _with_liquidation(SimPosition.process_orders)
    _costs = costs


def runner(run: Run) -> ScriptRunner:
    """Runner on the first market; the others are reachable with request.security."""
    main = run.markets[0]
    return ScriptRunner(
        run.strategy_path,
        [_ohlcv(b) for b in main.bars],
        symbol_info(main, run.spec.interval),
        security_data=_write_security(run),
        settings={
            "initial_capital": run.spec.capital,
            "commission_type": "percent",
            "commission_value": main.costs.taker_fee * 100,
            "slippage": perp.slippage_ticks(_slippage_closes(run), run.spec.slippage_bps,
                                            main.tick),
            # exchange-style maintenance liquidation replaces TradingView's margin calls
            "margin_long": 0,
            "margin_short": 0,
        },
    )


def _slippage_closes(run: Run) -> list[float]:
    """Paper/live re-run the same history plus one bar each time: price slippage on the warm-up
    bars only, so past fills (and sizes built on them) never move between runs."""
    return [b.close for b in run.markets[0].bars
            if run.live_from is None or b.time < run.live_from]


def block_orders(blocked: bool) -> None:
    """While blocked, every strategy.* order call does nothing (entry, exit, close, cancel)."""
    _strategy._orders_blocked = blocked


def symbol_info(m: MarketData, interval: str) -> SymInfo:
    return SymInfo(
        prefix=m.venue.upper(), description=m.symbol, ticker=m.symbol, currency="USD",
        basecurrency=m.symbol, period=PERIODS[interval], type="crypto", mintick=m.tick,
        pricescale=round(1 / m.tick), minmove=1, pointvalue=1.0, mincontract=m.lot,
        timezone="UTC", volumetype="base", opening_hours=[], session_starts=[], session_ends=[],
    )


def position() -> SimPosition:
    """The running strategy's position. Valid inside the `run_iter` loop."""
    return lib._script.position


def add_cash(pos: SimPosition, amount: float) -> None:
    """Books cash outside any trade (funding) so equity, net profit and sizing all see it."""
    if amount >= 0:
        pos.grossprofit += amount
    else:
        pos.grossloss -= amount


def cash(pos: SimPosition) -> float:
    """Capital plus realised PnL (fees and funding included)."""
    return lib._script.initial_capital + pos.netprofit


def _ohlcv(b) -> OHLCV:
    return OHLCV(timestamp=b.time * 1000, open=b.open, high=b.high, low=b.low, close=b.close,
                 volume=b.volume)


def _write_security(run: Run) -> dict[str, str]:
    """Writes markets[1:] as PyneCore data files; key "VENUE:SYMBOL:PERIOD" (request.security)."""
    period = PERIODS[run.spec.interval]
    out = {}
    for m in run.markets[1:]:
        base = run.dir / "data" / f"{m.venue.upper()}_{m.symbol}_{period}"
        with OHLCVWriter(base.with_suffix(".ohlcv"), period, truncate=True) as w:
            for b in m.bars:
                w.write(_ohlcv(b))
        symbol_info(m, run.spec.interval).save_toml(base.with_suffix(".toml"))
        out[f"{m.venue.upper()}:{m.symbol}:{period}"] = str(base)
    return out


def _is_maker(order: Order) -> bool:
    return order.limit is not None and order.stop is None and not order.is_market_order


def _with_venue_fee(fill_order):
    def fill(self, order, price, *args, **kwargs):
        script = lib._script
        saved = script.commission_value
        rate = _costs.maker_fee if _is_maker(order) else _costs.taker_fee
        script.commission_value = rate * 100
        try:
            return fill_order(self, order, price, *args, **kwargs)
        finally:
            script.commission_value = saved

    return fill


def _with_liquidation(process_orders):
    def process(self, *args, **kwargs):
        result = process_orders(self, *args, **kwargs)
        _liquidate_if_due(self)
        return result

    return process


def _liquidate_if_due(pos: SimPosition) -> None:
    if not pos.size:
        return
    liq = perp.liquidation_price(pos.size, pos.avg_price, cash(pos), _costs.maint_margin)
    fill = liq and perp.liquidation_fill(pos.size, liq, pos.o, pos.h, pos.l)
    if not fill:
        return
    first_new = len(pos.new_closed_trades)
    order = Order(None, -pos.size, order_type=_order_type_close, comment=LIQUIDATION)
    order.is_market_order = False
    order.bar_index = int(lib.bar_index)
    pos.fill_order(order, fill)
    pos._settle_close_pass_trades(first_new)
