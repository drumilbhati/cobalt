import unittest

from src.ledger import InsufficientFundsError, Ledger


class PublicLedgerTests(unittest.TestCase):
    def test_single_transfer_updates_both_accounts(self) -> None:
        ledger = Ledger([(1, 1000), (2, 500)])
        ledger.transfer(1, 2, 250)
        self.assertEqual(ledger.balance(1), 750)
        self.assertEqual(ledger.balance(2), 750)

    def test_insufficient_funds_leaves_balances_unchanged(self) -> None:
        ledger = Ledger([(1, 100), (2, 500)])
        with self.assertRaises(InsufficientFundsError):
            ledger.transfer(1, 2, 200)
        self.assertEqual(ledger.balance(1), 100)
        self.assertEqual(ledger.balance(2), 500)
