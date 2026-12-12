from dataclasses import dataclass
from enum import Enum
import threading
from typing import Dict, Optional


class RecordStatus(str, Enum):
    PROCESSING = "processing"
    APPLIED = "applied"


@dataclass(frozen=True)
class WebhookReceipt:
    event_id: str
    account_id: str
    amount_cents: int
    event_type: str
    ledger_balance_cents: int
    duplicate: bool = False


@dataclass
class IdempotencyRecord:
    event_id: str
    payload_hash: str
    status: RecordStatus
    receipt: Optional[WebhookReceipt] = None


class IdempotencyConflictError(ValueError):
    """Raised when an event_id is reused with a different payload."""


class InMemoryIdempotencyStore:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._records: Dict[str, IdempotencyRecord] = {}

    def get(self, event_id: str) -> Optional[IdempotencyRecord]:
        with self._lock:
            return self._records.get(event_id)

    def put(self, record: IdempotencyRecord) -> None:
        with self._lock:
            self._records[record.event_id] = record

    def delete(self, event_id: str) -> None:
        with self._lock:
            self._records.pop(event_id, None)
