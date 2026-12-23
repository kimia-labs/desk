"""Hand-computed checks for the pure parts: stats, funding, run folder.

Run (from client/src-tauri/python): <bundled python> -I -m unittest discover -s tests -t .
"""

import json
import math
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from kimia_bt import funding, ledger, perp, rundir, stats

H = 3600


def trade(pnl, exit_time=2, fees=1.0, funding_=0.0):
    return stats.Trade("pacifica:BTC", "long", 1.0, 1, 100.0, exit_time, 101.0, pnl, fees, funding_)


class StatsTest(unittest.TestCase):
    def test_drawdown_is_worst_fall_from_a_peak(self):
        # peak 120 → 90 is -25%; later 130 → 117 is only -10%
        self.assertAlmostEqual(stats.max_drawdown([100, 120, 90, 130, 117]), 0.25)
        self.assertEqual(stats.max_drawdown([100, 110, 120]), 0.0)

    def test_summary_by_hand(self):
        equity = [(0, 1000.0), (H, 1010.0), (2 * H, 1005.0), (3 * H, 1020.0)]
        trades = [trade(30.0, fees=2.0, funding_=-1.0), trade(-10.0, fees=1.0),
                  trade(5.0, exit_time=None, fees=0.5)]
        s = stats.compute(1000.0, equity, trades, bar_seconds=H, bars_in_market=2)
        self.assertAlmostEqual(s["netPnl"], 20.0)
        self.assertAlmostEqual(s["returnPct"], 0.02)
        self.assertIsNone(s["cagr"], "3 hours is too short to annualise")
        self.assertAlmostEqual(s["maxDrawdown"], 5 / 1010)
        self.assertEqual(s["winRate"], 0.5, "open trade not counted")
        self.assertEqual(s["profitFactor"], 3.0)
        self.assertEqual(s["trades"], 3)
        self.assertAlmostEqual(s["fees"], 3.5)
        self.assertAlmostEqual(s["funding"], -1.0)
        self.assertEqual(s["exposure"], 0.5)
        # returns: +1%, -0.495%, +1.4925%; sharpe = mean/std * sqrt(8760)
        r = [0.01, 1005 / 1010 - 1, 1020 / 1005 - 1]
        m = sum(r) / 3
        sd = math.sqrt(sum((x - m) ** 2 for x in r) / 2)
        self.assertAlmostEqual(s["sharpe"], m / sd * math.sqrt(8760))
        dd = math.sqrt((1005 / 1010 - 1) ** 2 / 3)
        self.assertAlmostEqual(s["sortino"], m / dd * math.sqrt(8760))

    def test_cagr_over_a_year_and_undefined_ratios(self):
        year = 365 * 86_400
        s = stats.compute(1000.0, [(0, 1000.0), (year, 1100.0)], [], 86_400, 0)
        self.assertAlmostEqual(s["cagr"], 0.10)
        self.assertIsNone(s["sharpe"], "one return has no spread")
        self.assertIsNone(s["winRate"])
        self.assertIsNone(s["profitFactor"])


class FundingTest(unittest.TestCase):
    def test_rates_inside_a_bar_and_who_pays(self):
        clock = funding.FundingClock([(2 * H * 1000 + 5, 0.0002), (H * 1000, 0.0001)])
        self.assertAlmostEqual(clock.rate_in(H * 1000, 2 * H * 1000), 0.0001)
        self.assertAlmostEqual(clock.rate_in(0, 3 * H * 1000), 0.0003)
        self.assertEqual(clock.rate_in(3 * H * 1000, 4 * H * 1000), 0.0)
        # long 2 BTC at 50k, +0.01%: pays $10; the short side earns it
        self.assertAlmostEqual(funding.payment(2.0, 50_000.0, 0.0001), -10.0)
        self.assertAlmostEqual(funding.payment(-2.0, 50_000.0, 0.0001), 10.0)


class PerpTest(unittest.TestCase):
    def test_liquidation_price_by_hand(self):
        # long 10 @ 100 with 99.6 cash, 1% maint: (1000 - 99.6) / 9.9
        self.assertAlmostEqual(perp.liquidation_price(10, 100, 99.6, 0.01), 900.4 / 9.9)
        # short 10 @ 100: (99.6 + 1000) / 10.1
        self.assertAlmostEqual(perp.liquidation_price(-10, 100, 99.6, 0.01), 1099.6 / 10.1)
        self.assertIsNone(perp.liquidation_price(0, 100, 99.6, 0.01))
        self.assertIsNone(perp.liquidation_price(1, 100, 1000, 0.01), "1x long can't go")

    def test_liquidation_fill_uses_the_open_on_gaps(self):
        self.assertEqual(perp.liquidation_fill(1, 90, 95, 96, 85), 90)
        self.assertEqual(perp.liquidation_fill(1, 90, 88, 89, 80), 88, "gapped below")
        self.assertIsNone(perp.liquidation_fill(1, 90, 95, 96, 91))
        self.assertEqual(perp.liquidation_fill(-1, 110, 115, 120, 112), 115, "gapped above")

    def test_slippage_bps_to_ticks(self):
        # 5 bps of 100 = 0.05 = 5 ticks of 0.01; at least one tick when asked for any
        self.assertEqual(perp.slippage_ticks([99, 100, 101], 5, 0.01), 5)
        self.assertEqual(perp.slippage_ticks([100], 0.1, 1.0), 1)
        self.assertEqual(perp.slippage_ticks([100], 0, 0.01), 0)


class LedgerTest(unittest.TestCase):
    def test_partial_close_takes_its_share(self):
        t = SimpleNamespace(entry_id="L", entry_bar_index=1, size=3.0)
        other = SimpleNamespace(entry_id="X", entry_bar_index=2, size=1.0)
        book = ledger.Ledger()
        book.accrue([t, other], -4.0)  # 3/4 to L, 1/4 to X
        part = SimpleNamespace(entry_id="L", entry_bar_index=1, size=1.0)
        rest = SimpleNamespace(entry_id="L", entry_bar_index=1, size=2.0)
        self.assertAlmostEqual(book.take(part, [rest, other]), -1.0)
        self.assertAlmostEqual(book.take(rest, [other]), -2.0)
        self.assertAlmostEqual(book.take(other, []), -1.0)


class RunDirTest(unittest.TestCase):
    def test_load_reads_spec_markets_and_csvs(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / "data").mkdir()
            market = {"id": "pacifica:BTC", "venue": "pacifica", "symbol": "BTC", "tick": 1.0,
                      "lot": 0.001, "costs": {"takerFee": 0.0004, "makerFee": 0.0001,
                                              "maintMargin": 0.01}}
            nofee = {**market, "id": "phoenix:ETH", "venue": "phoenix", "symbol": "ETH"}
            del nofee["costs"], nofee["lot"]
            spot = {**market, "id": "solana:M", "venue": "solana", "symbol": "M", "kind": "spot",
                    "decimals": 6}
            spec = {"strategy": "s", "markets": ["pacifica:BTC", "phoenix:ETH", "solana:M"],
                    "interval": "1h", "from": 0, "to": H, "capital": 1000, "slippageBps": 2}
            (d / "spec.json").write_text(json.dumps({"spec": spec, "markets": [market, nofee, spot]}))
            for stem in ["pacifica-BTC", "phoenix-ETH", "solana-M"]:
                (d / "data" / f"{stem}.csv").write_text(
                    "time,open,high,low,close,volume\n0,1,2,0.5,1.5,10\n3600,1.5,2,1,2,5\n")
            (d / "data" / "pacifica-BTC.funding.csv").write_text("time,rate\n3600000,0.0001\n")
            run = rundir.load(d)
        self.assertEqual(run.spec.slippage_bps, 2.0)
        btc, eth, sol = run.markets
        self.assertEqual((btc.costs.taker_fee, btc.lot, len(btc.bars)), (0.0004, 0.001, 2))
        self.assertEqual(btc.bars[1], rundir.Bar(3600, 1.5, 2.0, 1.0, 2.0, 5.0))
        self.assertEqual(btc.funding, [(3_600_000, 0.0001)])
        self.assertEqual((eth.costs, eth.lot, eth.funding), (rundir.FALLBACK_COSTS, 1.0, []))
        self.assertEqual((btc.spot, sol.spot, sol.tick), (False, True, 1e-6))


if __name__ == "__main__":
    unittest.main()
