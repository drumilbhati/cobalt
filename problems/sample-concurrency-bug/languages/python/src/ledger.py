import threading
import time
from typing import Dict, Iterable, Optional, Tuple


class InsufficientFundsError(ValueError):
    pass


class Ledger:
    def __init__(self, initial_balances: Iterable[Tuple[int, int]]) -> None:
        self._locks: Dict[int, threading.Lock] = {}
        self._balances: Dict[int, int] = {}
        for account_id, bal in initial_balances:
            self._locks[account_id] = threading.Lock()
            self._balances[account_id] = bal

    def balance(self, account_id: int) -> Optional[int]:
        lock = self._locks.get(account_id)
        if lock is None:
            return None
        with lock:
            return self._balances[account_id]

    def transfer(self, from_acct: int, to_acct: int, amount: int) -> None:
        """
        BUG: Acquires locks in caller-specified `(from_acct, to_acct)` order,
        causing a classic AB-BA deadlock under concurrent opposite-direction transfers.
        """
        if from_acct == to_acct:
            return
        from_lock = self._locks.get(from_acct)
        to_lock = self._locks.get(to_acct)
        if from_lock is None or to_lock is None:
            raise KeyError("unknown account")

        with from_lock:
            time.sleep(0.0005)
            with to_lock:
                if self._balances[from_acct] < amount:
                    raise InsufficientFundsError("insufficient funds")
                self._balances[from_acct] -= amount
                self._balances[to_acct] += amount
