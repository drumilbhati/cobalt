from dataclasses import dataclass
import hashlib
import json
from typing import Dict

from src.store import (
    IdempotencyRecord,
    InMemoryIdempotencyStore,
    RecordStatus,
    WebhookReceipt,
)


@dataclass(frozen=True)
class WebhookEvent:
    event_id: str
    event_type: str  # "payment.captured" | "payment.refunded"
    account_id: str
    amount_cents: int

    def payload_hash(self) -> str:
        raw = json.dumps(
            {
                "event_type": self.event_type,
                "account_id": self.account_id,
                "amount_cents": self.amount_cents,
            },
            sort_keys=True,
        )
        return hashlib.sha256(raw.encode("utf-8")).hexdigest()


class LedgerClient:
    def __init__(self) -> None:
        self._balances: Dict[str, int] = {}

    def balance(self, account_id: str) -> int:
        return self._balances.get(account_id, 0)

    def apply(self, account_id: str, delta_cents: int) -> int:
        new_bal = self._balances.get(account_id, 0) + delta_cents
        self._balances[account_id] = new_bal
        return new_bal


class WebhookProcessor:
    def __init__(self, store: InMemoryIdempotencyStore, ledger: LedgerClient) -> None:
        self.store = store
        self.ledger = ledger

    def handle(self, event: WebhookEvent) -> WebhookReceipt:
        """
        BUGS:
        1. Does not check existing records or payload conflicts.
        2. Not safe under concurrent duplicate deliveries.
        3. Leaves stale PROCESSING state if `ledger.apply` fails partway through.
        """
        payload_hash = event.payload_hash()
        self.store.put(
            IdempotencyRecord(
                event_id=event.event_id,
                payload_hash=payload_hash,
                status=RecordStatus.PROCESSING,
            )
        )

        delta = (
            event.amount_cents
            if event.event_type == "payment.captured"
            else -event.amount_cents
        )
        new_balance = self.ledger.apply(event.account_id, delta)

        receipt = WebhookReceipt(
            event_id=event.event_id,
            account_id=event.account_id,
            amount_cents=event.amount_cents,
            event_type=event.event_type,
            ledger_balance_cents=new_balance,
            duplicate=False,
        )
        self.store.put(
            IdempotencyRecord(
                event_id=event.event_id,
                payload_hash=payload_hash,
                status=RecordStatus.APPLIED,
                receipt=receipt,
            )
        )
        return receipt
