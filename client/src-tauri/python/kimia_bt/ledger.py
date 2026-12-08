"""Credits funding to the trades that were open when it settled.

A payment is split across open trades by size. When (part of) a trade closes, it takes its share of
what its entry accrued; the rest stays with the part still open.
"""

from collections import defaultdict


def entry_key(t) -> tuple:
    """Partial closes of one entry share this key."""
    return (t.entry_id, t.entry_bar_index)


class Ledger:
    def __init__(self):
        self._accrued: dict[tuple, float] = defaultdict(float)

    def accrue(self, open_trades, amount: float) -> None:
        total = sum(abs(t.size) for t in open_trades)
        if not total:
            return
        for t in open_trades:
            self._accrued[entry_key(t)] += amount * abs(t.size) / total

    def take(self, closed, open_trades) -> float:
        """Funding owed to `closed`, removed from its entry's balance."""
        key = entry_key(closed)
        still_open = sum(abs(t.size) for t in open_trades if entry_key(t) == key)
        share = abs(closed.size) / (abs(closed.size) + still_open)
        amount = self._accrued[key] * share
        self._accrued[key] -= amount
        return amount
