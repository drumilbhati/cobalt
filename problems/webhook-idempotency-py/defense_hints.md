# Code Defense Hints

- Ask why `InMemoryIdempotencyStore` needs an atomic `acquire_or_get` / per-key lock rather than separate `get()` and `put()` calls.
- Ask what happens if `LedgerClient.apply` succeeds or fails and how stale `PROCESSING` markers are cleaned up.
- Ask how payload mismatch detection prevents an attacker or buggy client from reusing an `event_id` with altered amounts.
