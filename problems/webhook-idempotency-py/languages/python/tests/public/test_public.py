import unittest

from src.processor import LedgerClient, WebhookEvent, WebhookProcessor
from src.store import InMemoryIdempotencyStore


class PublicWebhookTests(unittest.TestCase):
    def test_single_capture_updates_balance(self) -> None:
        store = InMemoryIdempotencyStore()
        ledger = LedgerClient()
        processor = WebhookProcessor(store, ledger)

        receipt = processor.handle(
            WebhookEvent(
                event_id="evt_001",
                event_type="payment.captured",
                account_id="acct_a",
                amount_cents=2500,
            )
        )
        self.assertEqual(receipt.ledger_balance_cents, 2500)
        self.assertFalse(receipt.duplicate)
        self.assertEqual(ledger.balance("acct_a"), 2500)

    def test_capture_then_refund_updates_balance(self) -> None:
        store = InMemoryIdempotencyStore()
        ledger = LedgerClient()
        processor = WebhookProcessor(store, ledger)

        processor.handle(
            WebhookEvent(
                event_id="evt_001",
                event_type="payment.captured",
                account_id="acct_a",
                amount_cents=3000,
            )
        )
        receipt = processor.handle(
            WebhookEvent(
                event_id="evt_002",
                event_type="payment.refunded",
                account_id="acct_a",
                amount_cents=1200,
            )
        )
        self.assertEqual(receipt.ledger_balance_cents, 1800)


if __name__ == "__main__":
    unittest.main()
