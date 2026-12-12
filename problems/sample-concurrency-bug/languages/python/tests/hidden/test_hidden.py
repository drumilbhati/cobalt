import queue
import threading
import unittest

from src.ledger import Ledger


class HiddenLedgerTests(unittest.TestCase):
    def test_opposite_direction_concurrent_transfers_do_not_deadlock(self) -> None:
        ledger = Ledger([(1, 100_000), (2, 100_000)])
        done: queue.Queue[None] = queue.Queue()

        def worker(src: int, dst: int) -> None:
            for _ in range(100):
                ledger.transfer(src, dst, 1)
            done.put(None)

        t1 = threading.Thread(target=worker, args=(1, 2), daemon=True)
        t2 = threading.Thread(target=worker, args=(2, 1), daemon=True)
        t1.start()
        t2.start()

        for _ in range(2):
            try:
                done.get(timeout=3.0)
            except queue.Empty as exc:
                self.fail("deadlock detected under opposite-direction concurrent transfers")
                raise exc

        self.assertEqual(ledger.balance(1), 100_000)
        self.assertEqual(ledger.balance(2), 100_000)
