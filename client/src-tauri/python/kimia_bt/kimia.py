"""Strategy helpers for data PyneCore doesn't know about.

    from kimia_bt import kimia

    rate = kimia.funding_rate()               # traded market, settled during this bar
    eth = kimia.funding_rate("phoenix:ETH")   # any market of the run

    kimia.table("signals", df)                # any pandas DataFrame → a table in the Data tab
    kimia.row("signals", rsi=r, fast=f)       # or append one row per bar
"""

import re
from pathlib import Path

from pynecore import lib

from .funding import FundingClock

TABLES_DIR = "tables"
MAX_TABLES = 20
MAX_ROWS = 200_000  # per table; the rest is dropped (the Data tab says so)
_NAME = re.compile(r"^[A-Za-z0-9_-]{1,40}$")

_clocks: dict[str, FundingClock] = {}
_traded = ""
_bar_ms = 0
_tables: dict[str, object] = {}  # name → DataFrame, or a list of row dicts from `row`


def register(markets, bar_seconds: int) -> None:
    """Engine: makes the run's funding visible to the strategy."""
    global _traded, _bar_ms
    _clocks.clear()
    _clocks.update({m.id: FundingClock(m.funding) for m in markets})
    _traded, _bar_ms = markets[0].id, bar_seconds * 1000
    _tables.clear()


def table(name: str, data) -> None:
    """Shows `data` (a DataFrame, or anything `pandas.DataFrame()` accepts) as a table named
    `name` in the Data tab. Calling it again with the same name replaces the table."""
    import pandas as pd

    _check_name(name)
    _tables[name] = data if isinstance(data, pd.DataFrame) else pd.DataFrame(data)


def row(name: str, **values) -> None:
    """Appends one row (column=value) to the table `name`; columns are the union of all rows."""
    _check_name(name)
    rows = _tables.setdefault(name, [])
    if not isinstance(rows, list):
        raise ValueError(f"table {name!r} was set with kimia.table(); use one or the other")
    if len(rows) < MAX_ROWS:
        rows.append(values)


def write_tables(run_dir: Path) -> None:
    """Engine: saves every table as `tables/<name>.csv` (also after a failed run, to debug it)."""
    if not _tables:
        return
    import pandas as pd

    out = run_dir / TABLES_DIR
    out.mkdir(exist_ok=True)
    for name, data in _tables.items():
        df = pd.DataFrame(data) if isinstance(data, list) else data
        keep_index = not isinstance(df.index, pd.RangeIndex)  # e.g. a time index is data
        df.head(MAX_ROWS).to_csv(out / f"{name}.csv", index=keep_index)


def _check_name(name: str) -> None:
    if not isinstance(name, str) or not _NAME.match(name):
        raise ValueError(f"table name {name!r}: use 1-40 letters, digits, - or _")
    if name not in _tables and len(_tables) >= MAX_TABLES:
        raise ValueError(f"at most {MAX_TABLES} tables per run")


def funding_rate(market: str | None = None) -> float:
    """Sum of hourly rates settled during the current bar (fraction; + = longs pay). Known at
    the bar's close, when the strategy runs, so no look-ahead."""
    clock = _clocks.get(market or _traded)
    if clock is None:
        raise KeyError(f"{market} is not a market of this run: {', '.join(_clocks)}")
    start = int(lib._time)
    return clock.rate_in(start, start + _bar_ms)
