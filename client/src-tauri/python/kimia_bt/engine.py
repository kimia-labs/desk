"""The bar loop: runs the strategy through PyneCore, charges funding each bar, and collects trades,
the equity curve and stats into `result.json`'s shape (`BacktestResult` in crates/backtest)."""

import csv
import json
import math
import sys
from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path

from . import kimia, pyne, stats
from .funding import FundingClock, payment
from .ledger import Ledger
from .rundir import Run

BAR_SECONDS = {"1m": 60, "5m": 300, "15m": 900, "1h": 3600, "4h": 14_400, "1d": 86_400}
PROGRESS_STEPS = 100
MAX_EQUITY_POINTS = 5_000  # the chart needs no more; stats use every bar


def run(r: Run, out=sys.stdout) -> dict:
    market = r.markets[0]
    step = BAR_SECONDS[r.spec.interval]
    pyne.install(market.costs)
    kimia.register(r.markets, step)
    runner = pyne.runner(r)
    clock, ledger = FundingClock(market.funding), Ledger()
    trades: list[stats.Trade] = []
    equity: list[tuple[int, float]] = []
    in_market = 0
    every = max(1, len(market.bars) // PROGRESS_STEPS)

    for i, (candle, _plot, closed) in enumerate(runner.run_iter()):
        pos = pyne.position()
        if market.spot and pos.size < 0:
            raise ValueError("shorts not allowed on spot")
        trades += [_trade(t, market.id, ledger.take(t, pos.open_trades), closed=True)
               for t in closed]
        _charge_funding(pos, ledger, clock, candle, step)
        equity.append((candle.timestamp // 1000, pos.equity))
        in_market += pos.size != 0
        if i % every == 0:
            print(json.dumps({"progress": i / len(market.bars)}), file=out, flush=True)

    pos = pyne.position()
    trades += [_trade(t, market.id, ledger.take(t, []), closed=False) for t in pos.open_trades]
    _write_outputs(r.dir, trades, equity)
    return {
        "stats": stats.compute(r.spec.capital, equity, trades, step, in_market),
        "trades": [t.to_json() for t in trades],
        "equity": [{"time": t, "equity": e} for t, e in _thin(equity)],
    }


def signal(r: Run) -> dict:
    """Paper/live: the position the strategy wants after the last closed bar.

    Every call replays the stored bars, so the same bars always give the same answer and nothing
    has to survive between bars. Orders placed on the last bar fill at the next bar's open, which
    hasn't traded yet: one flat bar at the last close stands in for it, and the strategy can't
    place anything on that bar."""
    market = r.markets[0]
    step = BAR_SECONDS[r.spec.interval]
    last = market.bars[-1]
    ahead = replace(last, time=last.time + step, open=last.close, high=last.close, low=last.close)
    r = replace(r, markets=[replace(market, bars=[*market.bars, ahead]), *r.markets[1:]])
    pyne.install(market.costs)
    kimia.register(r.markets, step)
    clock, ledger = FundingClock(market.funding), Ledger()

    pyne.block_orders(market.bars[0].time < r.live_from)
    for candle, _plot, _closed in pyne.runner(r).run_iter():
        pos = pyne.position()
        time = candle.timestamp // 1000
        if time < ahead.time:
            _charge_funding(pos, ledger, clock, candle, step)
        # the strategy runs on the next bar once this loop asks for it
        pyne.block_orders(time + step < r.live_from or time + step >= ahead.time)
    target = float(pos.size)
    if not math.isfinite(target):
        raise ValueError(f"position size is {target}")
    return {"bar": last.time, "target": target}


def _charge_funding(pos, ledger: Ledger, clock: FundingClock, candle, step: int) -> None:
    rate = clock.rate_in(candle.timestamp, candle.timestamp + step * 1000)
    if not rate or not pos.size:
        return
    amount = payment(pos.size, candle.close, rate)
    pyne.add_cash(pos, amount)
    ledger.accrue(pos.open_trades, amount)


def _trade(t, market_id: str, funding: float, closed: bool) -> stats.Trade:
    """PyneCore trade → ours. Open trades have no exit (PyneCore marks it -1); their PnL is marked
    at the last close."""
    return stats.Trade(
        market=market_id,
        side="long" if t.size > 0 else "short",
        size=abs(t.size),
        entry_time=t.entry_time // 1000,
        entry_price=t.entry_price,
        exit_time=t.exit_time // 1000 if closed else None,
        exit_price=t.exit_price if closed else None,
        pnl=(t.profit or 0.0) + funding,
        fees=t.commission or 0.0,
        funding=funding,
        liquidated=t.exit_comment == pyne.LIQUIDATION,
    )


OUTPUT_DIR = "output"
TRADE_COLUMNS = ["market", "side", "size", "entry_time", "entry_price", "exit_time", "exit_price",
                 "pnl", "fees", "funding", "liquidated"]


def _write_outputs(run_dir: Path, trades: list[stats.Trade], equity: list[tuple[int, float]]) -> None:
    """Every trade and the per-bar equity (result.json's curve is thinned) as CSV, times in UTC."""
    out = run_dir / OUTPUT_DIR
    out.mkdir(exist_ok=True)
    with open(out / "trades.csv", "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(TRADE_COLUMNS)
        for t in trades:
            w.writerow([t.market, t.side, t.size, _utc(t.entry_time), t.entry_price,
                        _utc(t.exit_time), t.exit_price, t.pnl, t.fees, t.funding, t.liquidated])
    with open(out / "equity.csv", "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["time", "equity"])
        w.writerows((_utc(t), e) for t, e in equity)


def _utc(unix_s: int | None) -> str:
    return "" if unix_s is None else datetime.fromtimestamp(unix_s, UTC).strftime("%Y-%m-%d %H:%M")


def _thin(points: list, limit: int = MAX_EQUITY_POINTS) -> list:
    if len(points) <= limit:
        return points
    stride = -(-len(points) // limit)
    return points[::stride] + ([points[-1]] if (len(points) - 1) % stride else [])
