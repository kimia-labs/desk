"""End to end through PyneCore: each fixture's numbers are worked out by hand in its docstring.

Every test runs `python -I -m kimia_bt <dir>` in a fresh process (one run per process, like the
desk), so these also cover the entry point, result.json and error.json.
"""

import json
import subprocess
import sys
import tempfile
import textwrap
import unittest
from importlib.metadata import version
from pathlib import Path

H = 3600
T0 = 1_700_006_400  # on the hour
TEMPLATES = Path(__file__).parent.parent / "templates"
COSTS = {"takerFee": 0.0004, "makerFee": 0.0001, "maintMargin": 0.01}


def strategy(body: str, qty: float = 1) -> str:
    """A strategy with a fixed order size and `body` as main()."""
    return textwrap.dedent('''\
        """
        @pyne
        """
        from pynecore.lib import script, strategy, bar_index, close, request

        @script.strategy("t", default_qty_type=strategy.fixed, default_qty_value=%s)
        def main():
        ''') % qty + textwrap.indent(textwrap.dedent(body), "    ")


def flat_bars(n: int, price: float = 100.0) -> list[tuple]:
    return [(T0 + i * H, price, price, price, price, 1.0) for i in range(n)]


def run(code: str, bars: list[tuple], *, funding=(), capital=1000.0, slippage_bps=0.0,
        tick=0.01, extra: dict | None = None, files: tuple[str, ...] = (),
        kind: str = "perp", live_from: int | None = None) -> tuple[int, dict]:
    """Writes a run folder like the desk does and runs kimia_bt on it. `files`: run-folder paths
    whose text comes back under the output's "_files" key (None = not written)."""
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "data").mkdir()
        markets = {"pacifica:BTC": (bars, funding), **(extra or {})}
        meta = []
        for mid, (rows, rates) in markets.items():
            venue, symbol = mid.split(":")
            meta.append({"id": mid, "venue": venue, "symbol": symbol, "tick": tick, "lot": 0.001,
                         "costs": COSTS, "kind": kind, "decimals": 2})
            stem = d / "data" / mid.replace(":", "-")
            stem.with_suffix(".csv").write_text("time,open,high,low,close,volume\n" + "".join(
                ",".join(map(str, r)) + "\n" for r in rows))
            stem.with_suffix(".funding.csv").write_text("time,rate\n" + "".join(
                f"{t},{r}\n" for t, r in rates))
        spec = {"strategy": "t", "markets": list(markets), "interval": "1h", "from": bars[0][0],
                "to": bars[-1][0], "capital": capital, "slippageBps": slippage_bps}
        (d / "spec.json").write_text(json.dumps({"spec": spec, "markets": meta, "liveFrom": live_from}))
        (d / "strategy.py").write_text(code)
        p = subprocess.run([sys.executable, "-I", "-B", "-m", "kimia_bt", str(d)], capture_output=True,
                           text=True, timeout=120)
        done = "result.json" if live_from is None else "signal.json"
        out = d / (done if p.returncode == 0 else "error.json")
        if not out.exists():
            raise AssertionError(f"no output; stderr:\n{p.stderr}")
        result = json.loads(out.read_text())
        result["_files"] = {f: (d / f).read_text() if (d / f).exists() else None for f in files}
        return p.returncode, result


class SignalTest(unittest.TestCase):
    """Paper/live: `target` after the last closed bar."""

    def signal(self, body: str, bars, live_from: int, **kw) -> dict:
        rc, r = run(strategy(body), bars, live_from=live_from, **kw)
        self.assertEqual(rc, 0, r)
        r.pop("_files")
        return r

    def test_order_on_the_last_closed_bar_is_the_target(self):
        body = """
            if bar_index == 3:
                strategy.entry("L", strategy.long)
            if bar_index == 5:
                strategy.close("L")
        """
        want = {3: 0, 4: 1, 5: 1, 6: 0}
        for n, target in want.items():
            with self.subTest(bars=n):
                self.assertEqual(self.signal(body, flat_bars(n), T0 + 2 * H),
                                 {"bar": T0 + (n - 1) * H, "target": target})

    def test_warm_up_bars_place_no_orders_but_run_the_strategy(self):
        self.assertEqual(self.signal("""
            if bar_index == 1:
                strategy.entry("L", strategy.long)
        """, flat_bars(5), T0 + 3 * H)["target"], 0)
        self.assertEqual(self.signal("""
            from pynecore.lib import ta
            if ta.sma(close, 4) > 0:
                strategy.entry("L", strategy.long)
        """, flat_bars(5), T0 + 4 * H)["target"], 1, "the average is warm on the first live bar")

    def test_orders_from_the_stand_in_bar_are_ignored(self):
        """Bar 5 hasn't closed: an entry on it would be a look-ahead decision."""
        self.assertEqual(self.signal("""
            if bar_index == 5:
                strategy.entry("L", strategy.long)
        """, flat_bars(5), T0)["target"], 0)

    def test_limit_waits_for_its_price(self):
        body = """
            if bar_index == 2:
                strategy.entry("L", strategy.long, limit=99)
        """
        bars = flat_bars(4)
        self.assertEqual(self.signal(body, bars, T0)["target"], 0)
        bars.append((T0 + 4 * H, 100, 100, 98, 100, 1))
        self.assertEqual(self.signal(body, bars, T0)["target"], 1)

    def test_replay_never_moves_an_old_size(self):
        """Percent-of-equity size, prices then triple: the held size must not drift."""
        code = strategy("""
            if bar_index == 3:
                strategy.entry("L", strategy.long)
        """, qty=50).replace("strategy.fixed", "strategy.percent_of_equity")
        bars = [*flat_bars(4), *((T0 + i * H, 100 * i, 100 * i, 100 * i, 100 * i, 1) for i in range(4, 9))]
        sizes = set()
        for n in range(5, 10):
            rc, r = run(code, bars[:n], live_from=T0 + 2 * H, slippage_bps=10)
            self.assertEqual(rc, 0, r)
            sizes.add(r["target"])
        self.assertEqual(len(sizes), 1, sizes)

    def test_every_template_gives_a_signal(self):
        for path in sorted(TEMPLATES.glob("*.py")):
            with self.subTest(template=path.stem):
                rc, r = run(path.read_text(), flat_bars(300), live_from=T0 + 290 * H)
                self.assertEqual(rc, 0, r)

    def test_strategy_error_writes_error_json(self):
        rc, r = run(strategy("raise ValueError('no')"), flat_bars(3), live_from=T0)
        self.assertEqual(rc, 1)
        self.assertIn("ValueError", r["message"])


class EngineTest(unittest.TestCase):
    def test_pinned_pynecore_is_installed(self):
        from kimia_bt import pyne
        self.assertEqual(version("pynesys-pynecore"), pyne.PINNED)

    def test_fees_and_funding_on_a_flat_market(self):
        """Long 1 @ 100, signal bar 1 → fills bar 2 open; close signal bar 6 → fills bar 7 open.
        Fees: 2 fills x 100 x 0.04% = 0.08. Funding +0.01%/h settles every hour: charged on
        bars 2..6 (5 bars) x 1 x 100 x 0.0001 = 0.05 paid (long pays).
        PnL = -0.13; equity 999.87."""
        code = strategy("""
            if bar_index == 1:
                strategy.entry("L", strategy.long)
            if bar_index == 6:
                strategy.close("L")
        """)
        rates = [((T0 + i * H) * 1000, 0.0001) for i in range(10)]
        rc, r = run(code, flat_bars(10), funding=rates)
        self.assertEqual(rc, 0, r)
        [t] = r["trades"]
        self.assertEqual((t["side"], t["entryTime"], t["exitTime"]), ("long", T0 + 2 * H, T0 + 7 * H))
        self.assertAlmostEqual(t["fees"], 0.08)
        self.assertAlmostEqual(t["funding"], -0.05)
        self.assertAlmostEqual(t["pnl"], -0.13)
        s = r["stats"]
        self.assertAlmostEqual(s["netPnl"], -0.13)
        self.assertAlmostEqual(r["equity"][-1]["equity"], 999.87)
        self.assertAlmostEqual(s["funding"], -0.05)
        self.assertAlmostEqual(s["exposure"], 0.5, msg="5 of 10 bars in the market")

    def test_short_earns_positive_funding_and_open_trade_is_reported(self):
        """Short 2 @ 100 from bar 2, never closed; +0.01%/h on bars 2..4 → earns 3 x 2 x 100 x
        0.0001 = 0.06. Entry fee 2 x 100 x 0.04% = 0.08 (exit fee not charged while open)."""
        code = strategy("""
            if bar_index == 1:
                strategy.entry("S", strategy.short)
        """, qty=2)
        rates = [((T0 + i * H) * 1000, 0.0001) for i in range(5)]
        rc, r = run(code, flat_bars(5), funding=rates)
        self.assertEqual(rc, 0, r)
        [t] = r["trades"]
        self.assertEqual((t["side"], t["exitTime"], t["size"]), ("short", None, 2))
        self.assertAlmostEqual(t["funding"], 0.06)
        self.assertAlmostEqual(r["stats"]["netPnl"], 0.06 - 0.08, places=6)

    def test_limit_fill_pays_maker_and_market_pays_taker_with_slippage(self):
        """Limit buy @ 99 fills at 99 (maker 0.01%: 0.0099); market close at 100 with 5 bps
        slippage = 5 ticks of 0.01 against us → 99.95 (taker 0.04%: 0.03998). Fees 0.04988."""
        bars = [(T0, 100, 100, 100, 100, 1), (T0 + H, 100, 100, 98, 100, 1)] + [
            (T0 + i * H, 100, 100, 100, 100, 1) for i in range(2, 6)]
        code = strategy("""
            if bar_index == 0:
                strategy.entry("L", strategy.long, limit=99)
            if bar_index == 3:
                strategy.close("L")
        """)
        rc, r = run(code, bars, slippage_bps=5)
        self.assertEqual(rc, 0, r)
        [t] = r["trades"]
        self.assertEqual((t["entryPrice"], t["exitPrice"]), (99, 99.95))
        self.assertAlmostEqual(t["fees"], 99 * 0.0001 + 99.95 * 0.0004)

    def test_maintenance_breach_liquidates_at_the_liquidation_price(self):
        """Capital 100, long 10 @ 100 (10x). Entry fee 0.4 → cash 99.6.
        Liq = (10 x 100 - 99.6) / (10 x 0.99) = 90.9495 → 90.95 on the tick grid.
        Bar 4 opens 95, trades down to 85 → liquidated at 90.95. Exit fee 0.0004 x 909.5 =
        0.3638. Equity after: 99.6 + 10 x (90.95 - 100) - 0.3638 = 8.7362."""
        bars = flat_bars(4) + [(T0 + 4 * H, 95, 96, 85, 88, 1), (T0 + 5 * H, 88, 88, 88, 88, 1)]
        code = strategy("""
            if bar_index == 1:
                strategy.entry("L", strategy.long)
        """, qty=10)
        rc, r = run(code, bars, capital=100.0)
        self.assertEqual(rc, 0, r)
        [t] = r["trades"]
        self.assertTrue(t["liquidated"])
        self.assertEqual((t["exitTime"], t["exitPrice"]), (T0 + 4 * H, 90.95))
        self.assertAlmostEqual(r["equity"][-1]["equity"], 8.7362, places=3)

    def test_second_market_through_request_security(self):
        """BTC trades when ETH (second market) closes above 50."""
        eth = [(T0 + i * H, 40 + i * 5, 40 + i * 5, 40 + i * 5, 40 + i * 5, 1) for i in range(6)]
        code = strategy("""
            eth = request.security("PHOENIX:ETH", "60", close)
            if eth > 50 and strategy.position_size == 0:
                strategy.entry("L", strategy.long)
        """)
        rc, r = run(code, flat_bars(6), extra={"phoenix:ETH": (eth, [])})
        self.assertEqual(rc, 0, r)
        [t] = r["trades"]
        self.assertEqual(t["entryTime"], T0 + 4 * H, "ETH 55 on bar 3 → fill at bar 4 open")

    def test_every_template_runs_and_trades(self):
        """Sine-wave prices (period 40h) cross every average and band, then climb so the trend and
        breakout templates trigger too; +0.01%/h funding makes the carry template short."""
        import math
        bars = []
        for i in range(700):
            p = 100 + 10 * math.sin(i * 2 * math.pi / 40) + i * 0.01 + max(0, i - 400) * 0.5
            bars.append((T0 + i * H, p, p + 0.5, p - 0.5, p, 1.0))
        rates = [((T0 + i * H) * 1000, 0.0001) for i in range(700)]
        for path in sorted(TEMPLATES.glob("*.py")):
            with self.subTest(template=path.stem):
                rc, r = run(path.read_text(), bars, funding=rates)
                self.assertEqual(rc, 0, r)
                self.assertGreater(r["stats"]["trades"], 0)
        _, carry = run((TEMPLATES / "funding_carry.py").read_text(), bars, funding=rates)
        self.assertEqual(carry["trades"][0]["side"], "short")
        self.assertGreater(carry["stats"]["funding"], 0, "shorts earn when longs pay")

    def test_strategy_tables_and_full_outputs_are_saved_as_csv(self):
        """A DataFrame table, a per-bar row table, and every trade + per-bar equity, times UTC."""
        code = strategy("""
            from kimia_bt import kimia
            import pandas as pd
            kimia.row("bars", i=bar_index, close=close)  # PyneCore: bar_index (and int()) are floats
            if bar_index == 0:
                kimia.table("levels", pd.DataFrame({"name": ["a, b"], "price": [1.5]}))
            if bar_index == 1:
                strategy.entry("L", strategy.long)
        """)
        rc, r = run(code, flat_bars(4), files=("tables/bars.csv", "tables/levels.csv",
                                                "output/trades.csv", "output/equity.csv"))
        self.assertEqual(rc, 0, r)
        f = r["_files"]
        self.assertEqual(f["tables/bars.csv"].splitlines(), ["i,close", "0.0,100.0", "1.0,100.0", "2.0,100.0", "3.0,100.0"])
        self.assertEqual(f["tables/levels.csv"].splitlines(), ["name,price", '"a, b",1.5'])
        trades = f["output/trades.csv"].splitlines()
        self.assertEqual(trades[0].split(",")[:4], ["market", "side", "size", "entry_time"])
        self.assertIn("pacifica:BTC,long,1", trades[1])
        self.assertIn("2023-11-15 02:00", trades[1], "entry at T0 + 2h, UTC")
        self.assertEqual(len(f["output/equity.csv"].splitlines()), 1 + 4, "header + every bar")

    def test_tables_survive_a_failed_run_and_bad_names_fail_it(self):
        code = strategy("""
            from kimia_bt import kimia
            kimia.row("dbg", i=bar_index)
            if bar_index == 2:
                raise ValueError("boom")
        """)
        rc, r = run(code, flat_bars(4), files=("tables/dbg.csv",))
        self.assertEqual(rc, 1)
        self.assertEqual(r["_files"]["tables/dbg.csv"].splitlines(), ["i", "0.0", "1.0", "2.0"])
        rc, e = run(strategy('from kimia_bt import kimia\nkimia.row("../x", a=1)\n'), flat_bars(2))
        self.assertEqual(rc, 1)
        self.assertIn("table name", e["message"])

    def test_spot_refuses_shorts(self):
        code = strategy("""
            if bar_index == 1:
                strategy.entry("S", strategy.short)
        """)
        rc, e = run(code, flat_bars(5), kind="spot")
        self.assertEqual(rc, 1)
        self.assertIn("shorts not allowed on spot", e["message"])

    def test_errors_point_at_the_strategy_line(self):
        rc, e = run(strategy("x = undefined_name + 1\n"), flat_bars(3))
        self.assertEqual(rc, 1)
        self.assertTrue(e["message"].startswith("NameError"), e)
        self.assertEqual(e["line"], 8)
        rc, e = run(strategy("if True\n    pass\n"), flat_bars(3))
        self.assertEqual((rc, e["line"]), (1, 8))
        self.assertTrue(e["message"].startswith("SyntaxError"), e)


if __name__ == "__main__":
    unittest.main()
