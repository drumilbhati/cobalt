# Code Defense Hints

- Ask why acquiring per-account mutexes in caller-supplied `(from, to)` order leads to AB-BA deadlock under concurrent transfers.
- Ask how global canonical lock ordering (e.g., locking `min(from, to)` before `max(from, to)`) eliminates lock-order cycles without serializing disjoint account pairs (`A -> B` and `C -> D`).
- Ask what edge cases exist when `from == to`, `amount <= 0`, or insufficient funds occur while holding locks.
