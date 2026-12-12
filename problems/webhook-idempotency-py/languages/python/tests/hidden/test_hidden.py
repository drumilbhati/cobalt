import threading
import time
import unittest

from src.processor import LedgerClient, WebhookEvent, WebhookProcessor
from src.store import IdempotencyConflictError, InMemoryIdempotencyStore


class FlakyLedger(LedgerClient):
    def __init__(self, fail_times: int = 1) -> None:
        super().__init__()
        self._remaining_failures = fail_times
        self.calls = 0

    def apply(self, account_id: str, delta_cents: int) -> int:
        self.calls += 1
        if self._remaining_failures > 0:
            self._remaining_failures -= 1
            raise RuntimeError("transient downstream timeout")
        time.sleep(0.02)
        return super().apply(account_id, delta_cents)


class HiddenWebhookTests(unittest.TestCase):
    def test_duplicate_delivery_is_idempotent(self) -> None:
        processor = WebhookProcessor(InMemoryIdempotencyStore(), LedgerClient())
        ev = WebhookEvent("evt_dup", "payment.captured", "acct_1", 1000)

        r1 = processor.handle(ev)
        r2 = processor.handle(ev)

        self.assertFalse(r1.duplicate)
        self.assertTrue(r2.duplicate)
        self.assertEqual(r2.ledger_balance_cents, 1000)
        self.assertEqual(processor.ledger.balance("acct_1"), 1000)

    def test_conflicting_payload_raises_conflict_error(self) -> None:
        processor = WebhookProcessor(InMemoryIdempotencyStore(), LedgerClient())
        processor.handle(WebhookEvent("evt_c", "payment.captured", "acct_1", 1000))

        with self.assertRaises(IdempotencyConflictError):
            processor.handle(WebhookEvent("evt_c", "payment.captured", "acct_1", 9999))

    def test_retry_succeeds_after_transient_failure(self) -> None:
        ledger = FlakyLedger(fail_times=1)
        processor = WebhookProcessor(InMemoryIdempotencyStore(), ledger)
        ev = WebhookEvent("evt_flaky", "payment.captured", "acct_1", 500)

        with self.assertRaises(RuntimeError):
            processor.handle(ev)

        receipt = processor.handle(ev)
        self.assertEqual(receipt.ledger_balance_cents, 500)
        self.assertEqual(ledger.balance("acct_1"), 500)

    def test_concurrent_duplicates_apply_exactly_once(self) -> None:
        ledger = FlakyLedger(fail_times=0)
        processor = WebhookProcessor(InMemoryIdempotencyStore(), ledger)
        ev = WebhookEvent("evt_race", "payment.captured", "acct_race", 700)
        results = []
        lock = threading.Lock()

        def worker() -> None:
            res = processor.handle(ev)
            with lock:
                results.append(res)

        threads = [threading.Thread(target=worker) for _ in range(8)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()

        self.assertEqual(ledger.balance("acct_race"), 700)
        self.assertEqual(len(results), 8)
        self.assertEqual(sum(1 for r in results if not r.duplicate), 1)
